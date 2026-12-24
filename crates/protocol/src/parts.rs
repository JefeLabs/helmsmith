//! A reply's parts, in the Agent Client Protocol's shapes: a thought, a tool
//! call (with its diffs), a proposed plan, the to-do list, an artifact and
//! the daemon's own notice. Each is stored as one chat message, whose `kind`
//! says which part its `part` holds; a text message has none. The field
//! names are ACP's own (camelCase), and what is ours is under `_meta`.
//!
//! Four more kinds are cards that point at a thing kept elsewhere: an
//! approval, a question the agent asks, a flow run's step and an intent.
//! Each holds the thing's id and a short snapshot; the truth stays with the
//! thing. Nothing writes them yet.
//!
//! A part's `Debug` prints only its ids, kinds, statuses, priorities and
//! counts: never a text, a path, or a tool's input or output.

use std::fmt;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::flow_run::StepState;
use crate::ids::{ActionRunId, FlowRunId, IntentId};
use crate::intent::IntentState;

/// What a chat message is: its `kind` on the wire. A `text` message, a
/// user's or an assistant's, has no part; a `notice` is the daemon's own
/// sentence during a turn.
///
/// `Unknown` is any word this build does not know, read from a newer peer.
/// It is only ever read: it is in neither [`PartKind::ALL`] nor the schema,
/// and the daemon stores only the kinds it made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    Text,
    Thought,
    ToolCall,
    Plan,
    Todo,
    Artifact,
    Notice,
    Approval,
    Ask,
    Step,
    Task,
    #[serde(other)]
    #[cfg_attr(feature = "schema", schemars(skip))]
    Unknown,
}

impl PartKind {
    /// Every kind that is written, in the order of the wire's list;
    /// `Unknown` is left out.
    pub const ALL: [PartKind; 11] = [
        PartKind::Text,
        PartKind::Thought,
        PartKind::ToolCall,
        PartKind::Plan,
        PartKind::Todo,
        PartKind::Artifact,
        PartKind::Notice,
        PartKind::Approval,
        PartKind::Ask,
        PartKind::Step,
        PartKind::Task,
    ];

    /// The kind's word on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            PartKind::Text => "text",
            PartKind::Thought => "thought",
            PartKind::ToolCall => "tool_call",
            PartKind::Plan => "plan",
            PartKind::Todo => "todo",
            PartKind::Artifact => "artifact",
            PartKind::Notice => "notice",
            PartKind::Approval => "approval",
            PartKind::Ask => "ask",
            PartKind::Step => "step",
            PartKind::Task => "task",
            PartKind::Unknown => "unknown",
        }
    }
}

/// The `_meta` of a thought and a plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FoldMeta {
    /// This is the folded form of a larger whole.
    pub more: bool,
}

/// A thought (ACP's `agent_thought_chunk`), stored whole when it ends.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Thought {
    /// `None` in the folded form; `Some("")` when no text came.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_tokens: Option<u64>,
    #[serde(rename = "_meta")]
    pub meta: FoldMeta,
}

/// A tool call (ACP's `ToolCall`), sent whole each time it changes.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    /// The program's own id for the call.
    pub tool_call_id: String,
    /// One line: the command, the path, the pattern.
    pub title: String,
    pub kind: ToolKind,
    pub status: ToolStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_output: Option<Value>,
    pub content: Vec<ToolCallContent>,
    pub locations: Vec<Location>,
    #[serde(rename = "_meta")]
    pub meta: ToolCallMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Read,
    Edit,
    Delete,
    Move,
    Search,
    Execute,
    Think,
    Fetch,
    SwitchMode,
    Other,
}

impl ToolKind {
    /// Its word on the wire, for `Debug`.
    fn word(self) -> &'static str {
        match self {
            ToolKind::Read => "read",
            ToolKind::Edit => "edit",
            ToolKind::Delete => "delete",
            ToolKind::Move => "move",
            ToolKind::Search => "search",
            ToolKind::Execute => "execute",
            ToolKind::Think => "think",
            ToolKind::Fetch => "fetch",
            ToolKind::SwitchMode => "switch_mode",
            ToolKind::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

impl ToolStatus {
    /// The call has not ended: it is `pending` or `in_progress`.
    pub fn is_running(self) -> bool {
        matches!(self, ToolStatus::Pending | ToolStatus::InProgress)
    }

    /// Its word on the wire.
    pub fn word(self) -> &'static str {
        match self {
            ToolStatus::Pending => "pending",
            ToolStatus::InProgress => "in_progress",
            ToolStatus::Completed => "completed",
            ToolStatus::Failed => "failed",
        }
    }
}

/// An item of a tool call's `content`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolCallContent {
    /// A text output: `{"type":"content","content":{"type":"text","text":…}}`.
    Content { content: ContentBlock },
    /// A file's change, whole: `{"type":"diff","path","oldText","newText"}`.
    Diff(Diff),
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentBlock {
    Text { text: String },
}

/// ACP's diff: a file's whole text before and after, with nothing of ours.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Diff {
    /// The file's absolute path.
    pub path: String,
    /// The whole text before; always written, `null` for a new file.
    pub old_text: Option<String>,
    /// The whole text after; never cut.
    pub new_text: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub path: String,
    /// Counted from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

/// What is ours in a tool call. No `Debug`: it holds the program's words.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ToolCallMeta {
    /// The program's name for the tool (`Bash`, `Edit`).
    pub tool: String,
    pub more: bool,
    /// The turn ended while the call ran.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ended_with_turn: bool,
    /// One patch per changed file whose change is known, on any tool call.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diffs: Vec<FilePatch>,
    /// Files the program changed but did not report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more_files: Option<u32>,
    /// The patches a bound or the fold left out, summed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diffs_folded: Option<DiffsFolded>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub_agent: Option<SubAgent>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct DiffsFolded {
    pub files: u32,
    pub added: u32,
    pub removed: u32,
}

/// What a sub-agent's call did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct SubAgent {
    pub tool_uses: u64,
    pub duration_ms: u64,
}

/// One file's change as a unified diff, with its counts.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FilePatch {
    pub path: String,
    /// The unified diff of this one file; empty in the folded form.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub patch: String,
    /// The lines added and removed, always whole.
    pub added: u32,
    pub removed: u32,
    /// The patch was cut at its bound.
    pub cut: bool,
    /// The hunks' line numbers are the file's.
    pub positions: bool,
    /// The file's `Diff` was left out because a text was too large.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub texts_omitted: bool,
}

/// A proposed plan: ACP's `plan_update` in its Markdown form.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PlanPart {
    #[serde(rename = "type")]
    pub form: PlanForm,
    pub plan_id: String,
    /// The plan's Markdown.
    pub content: String,
    /// Always written; `null` for Claude Code.
    pub path: Option<String>,
    #[serde(rename = "_meta")]
    pub meta: FoldMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PlanForm {
    Markdown,
}

/// The to-do list the agent keeps while it works: ACP's `plan` entries.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TodoList {
    pub entries: Vec<PlanEntry>,
    #[serde(rename = "_meta")]
    pub meta: TodoMeta,
}

impl TodoList {
    /// The counts of its entries.
    pub fn counts(&self) -> TodoCounts {
        let mut counts = TodoCounts {
            done: 0,
            in_progress: 0,
            all: 0,
        };
        for entry in &self.entries {
            counts.all = counts.all.saturating_add(1);
            match entry.status {
                EntryStatus::Completed => counts.done = counts.done.saturating_add(1),
                EntryStatus::InProgress => {
                    counts.in_progress = counts.in_progress.saturating_add(1);
                }
                EntryStatus::Pending => {}
            }
        }
        counts
    }
}

/// What is ours in a to-do list. No `Debug`: it holds the program's words.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TodoMeta {
    pub session_id: Option<String>,
    pub counts: TodoCounts,
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TodoCounts {
    pub done: u32,
    pub in_progress: u32,
    pub all: u32,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PlanEntry {
    pub content: String,
    pub priority: Priority,
    pub status: EntryStatus,
    #[serde(rename = "_meta")]
    pub meta: EntryMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum EntryStatus {
    Pending,
    InProgress,
    Completed,
}

/// What is ours in a to-do entry. No `Debug`: it holds the program's words.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct EntryMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_form: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
}

/// An artifact: ACP's `resource_link` content block.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ResourceLink {
    #[serde(rename = "type")]
    pub link: LinkType,
    pub uri: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(rename = "_meta")]
    pub meta: LinkMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum LinkType {
    ResourceLink,
}

/// What is ours in an artifact. No `Debug`: it holds a path.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct LinkMeta {
    pub relative_path: String,
    pub more: bool,
}

/// The daemon's own sentence during a turn: ACP's `notice`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    /// The sentence.
    pub title: String,
    pub severity: NoticeSeverity,
    #[serde(rename = "_meta")]
    pub meta: NoticeMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum NoticeSeverity {
    Info,
    Warning,
    Error,
    Other,
}

/// What is ours in a notice. No `Debug`, as with the other `_meta`s.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct NoticeMeta {
    /// Who said it: `sandbox`, or `sign_in` (a line about the turn's
    /// sign-in).
    pub source: String,
    pub more: bool,
    /// What a notice brought in from CLI says; only on those.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli: Option<crate::cli::CliNotice>,
}

/// A thing that waits for a yes or a no. The answer goes to the route its
/// subject already has.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    pub subject: ApprovalSubject,
    pub title: String,
    pub summary: String,
    pub state: ApprovalState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub deadline: Option<DateTime<Utc>>,
    #[serde(rename = "_meta")]
    pub meta: FoldMeta,
}

/// What an approval is for.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ApprovalSubject {
    /// An action run, and the digest of the plan it would carry out.
    ActionRun {
        id: ActionRunId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plan_digest: Option<String>,
    },
    /// A step of a flow run.
    FlowStep { run_id: FlowRunId, step: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ApprovalState {
    Waiting,
    Approved,
    Rejected,
    Expired,
    Withdrawn,
}

/// A question from the agent, answered by an ordinary message.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Ask {
    pub question: String,
    pub state: AskState,
    #[serde(rename = "_meta")]
    pub meta: FoldMeta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AskState {
    Waiting,
    Answered,
}

/// One step of a flow run, as this agent works on it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct StepPart {
    pub run_id: FlowRunId,
    /// The step's name in its flow.
    pub step: String,
    /// The step's kind in its flow.
    pub kind: String,
    pub state: StepState,
    pub attempt: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(rename = "_meta")]
    pub meta: FoldMeta,
}

/// An intent that came out of this chat.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct TaskPart {
    pub intent_id: IntentId,
    pub title: String,
    pub state: IntentState,
    #[serde(rename = "_meta")]
    pub meta: FoldMeta,
}

/// A message's part, typed. It is not written as an enum: the message's
/// `kind` says which it is ([`Part::to_value`], [`Part::from_value`]).
// A part is made, written or read one at a time; boxing the tool call (the
// largest when serde_json keeps its maps' order) would only complicate the
// `Part::ToolCall(ToolCall)` every reader matches.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, PartialEq)]
pub enum Part {
    Thought(Thought),
    ToolCall(ToolCall),
    Plan(PlanPart),
    Todo(TodoList),
    Artifact(ResourceLink),
    Notice(Notice),
    Approval(Approval),
    Ask(Ask),
    Step(StepPart),
    Task(TaskPart),
}

impl Part {
    /// The kind of message that holds it.
    pub fn kind(&self) -> PartKind {
        match self {
            Part::Thought(_) => PartKind::Thought,
            Part::ToolCall(_) => PartKind::ToolCall,
            Part::Plan(_) => PartKind::Plan,
            Part::Todo(_) => PartKind::Todo,
            Part::Artifact(_) => PartKind::Artifact,
            Part::Notice(_) => PartKind::Notice,
            Part::Approval(_) => PartKind::Approval,
            Part::Ask(_) => PartKind::Ask,
            Part::Step(_) => PartKind::Step,
            Part::Task(_) => PartKind::Task,
        }
    }

    /// The part's JSON, without its kind.
    ///
    /// # Errors
    /// [`PartError::Shape`] when serde cannot write it.
    pub fn to_value(&self) -> Result<Value, PartError> {
        let written = match self {
            Part::Thought(thought) => serde_json::to_value(thought),
            Part::ToolCall(call) => serde_json::to_value(call),
            Part::Plan(plan) => serde_json::to_value(plan),
            Part::Todo(list) => serde_json::to_value(list),
            Part::Artifact(link) => serde_json::to_value(link),
            Part::Notice(notice) => serde_json::to_value(notice),
            Part::Approval(approval) => serde_json::to_value(approval),
            Part::Ask(ask) => serde_json::to_value(ask),
            Part::Step(step) => serde_json::to_value(step),
            Part::Task(task) => serde_json::to_value(task),
        };
        written.map_err(|_| PartError::Shape(self.kind().as_str()))
    }

    /// Reads `value` as the part of a message of `kind`.
    ///
    /// # Errors
    /// [`PartError::TextHasNoPart`] for `PartKind::Text`; [`PartError::Shape`]
    /// when `value` is not that kind's shape, and always for
    /// `PartKind::Unknown`, whose shape this build does not know.
    pub fn from_value(kind: PartKind, value: Value) -> Result<Part, PartError> {
        let read = match kind {
            PartKind::Text => return Err(PartError::TextHasNoPart),
            PartKind::Thought => serde_json::from_value(value).map(Part::Thought),
            PartKind::ToolCall => serde_json::from_value(value).map(Part::ToolCall),
            PartKind::Plan => serde_json::from_value(value).map(Part::Plan),
            PartKind::Todo => serde_json::from_value(value).map(Part::Todo),
            PartKind::Artifact => serde_json::from_value(value).map(Part::Artifact),
            PartKind::Notice => serde_json::from_value(value).map(Part::Notice),
            PartKind::Approval => serde_json::from_value(value).map(Part::Approval),
            PartKind::Ask => serde_json::from_value(value).map(Part::Ask),
            PartKind::Step => serde_json::from_value(value).map(Part::Step),
            PartKind::Task => serde_json::from_value(value).map(Part::Task),
            PartKind::Unknown => return Err(PartError::Shape(PartKind::Unknown.as_str())),
        };
        read.map_err(|_| PartError::Shape(kind.as_str()))
    }
}

/// Why a part could not be written or read. Its message names the kind
/// only, never the part's JSON.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PartError {
    #[error("a text message has no part")]
    TextHasNoPart,
    /// The kind's word.
    #[error("a stored {0} part is not in its shape")]
    Shape(&'static str),
}

impl fmt::Debug for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Part::Thought(thought) => f.debug_tuple("Thought").field(thought).finish(),
            Part::ToolCall(call) => f.debug_tuple("ToolCall").field(call).finish(),
            Part::Plan(plan) => f.debug_tuple("Plan").field(plan).finish(),
            Part::Todo(list) => f.debug_tuple("Todo").field(list).finish(),
            Part::Artifact(link) => f.debug_tuple("Artifact").field(link).finish(),
            Part::Notice(notice) => f.debug_tuple("Notice").field(notice).finish(),
            Part::Approval(approval) => f.debug_tuple("Approval").field(approval).finish(),
            Part::Ask(ask) => f.debug_tuple("Ask").field(ask).finish(),
            Part::Step(step) => f.debug_tuple("Step").field(step).finish(),
            Part::Task(task) => f.debug_tuple("Task").field(task).finish(),
        }
    }
}

impl fmt::Debug for Thought {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Thought")
            .field("text", &self.text.as_ref().map(String::len))
            .field("durationMs", &self.duration_ms)
            .field("estimatedTokens", &self.estimated_tokens)
            .finish()
    }
}

impl fmt::Debug for ToolCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolCall")
            .field("toolCallId", &self.tool_call_id)
            .field("kind", &format_args!("{}", self.kind.word()))
            .field("status", &format_args!("{}", self.status.word()))
            .field("content", &self.content.len())
            .field("locations", &self.locations.len())
            .field("diffs", &self.meta.diffs.len())
            .finish()
    }
}

impl fmt::Debug for ToolCallContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ToolCallContent::Content { content } => {
                f.debug_struct("Content").field("content", content).finish()
            }
            ToolCallContent::Diff(diff) => f.debug_tuple("Diff").field(diff).finish(),
        }
    }
}

impl fmt::Debug for ContentBlock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ContentBlock::Text { text } => {
                f.debug_struct("Text").field("text", &text.len()).finish()
            }
        }
    }
}

impl fmt::Debug for Diff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Diff")
            .field("oldText", &self.old_text.as_ref().map(String::len))
            .field("newText", &self.new_text.len())
            .finish()
    }
}

impl fmt::Debug for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Location")
            .field("line", &self.line)
            .finish()
    }
}

impl fmt::Debug for FilePatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FilePatch")
            .field("patch", &self.patch.len())
            .field("added", &self.added)
            .field("removed", &self.removed)
            .field("cut", &self.cut)
            .field("positions", &self.positions)
            .field("textsOmitted", &self.texts_omitted)
            .finish()
    }
}

impl fmt::Debug for PlanPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlanPart")
            .field("planId", &self.plan_id)
            .field("content", &self.content.len())
            .finish()
    }
}

impl fmt::Debug for TodoList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TodoList")
            .field("entries", &self.entries)
            .field("counts", &self.meta.counts)
            .finish()
    }
}

impl fmt::Debug for PlanEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlanEntry")
            .field("taskId", &self.meta.task_id)
            .field("priority", &self.priority)
            .field("status", &self.status)
            .field("content", &self.content.len())
            .finish()
    }
}

impl fmt::Debug for ResourceLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResourceLink")
            .field("size", &self.size)
            .finish()
    }
}

impl fmt::Debug for Notice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Notice")
            .field("severity", &self.severity)
            .field("title", &self.title.len())
            .finish()
    }
}

impl fmt::Debug for Approval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Approval")
            .field("subject", &self.subject)
            .field("state", &self.state)
            .field("title", &self.title.len())
            .field("summary", &self.summary.len())
            .finish()
    }
}

impl fmt::Debug for ApprovalSubject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApprovalSubject::ActionRun { id, .. } => {
                f.debug_struct("ActionRun").field("id", id).finish()
            }
            ApprovalSubject::FlowStep { run_id, .. } => {
                f.debug_struct("FlowStep").field("runId", run_id).finish()
            }
        }
    }
}

impl fmt::Debug for Ask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ask")
            .field("state", &self.state)
            .field("question", &self.question.len())
            .finish()
    }
}

impl fmt::Debug for StepPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StepPart")
            .field("runId", &self.run_id)
            .field("state", &self.state)
            .field("attempt", &self.attempt)
            .finish()
    }
}

impl fmt::Debug for TaskPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TaskPart")
            .field("intentId", &self.intent_id)
            .field("state", &self.state)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const PATCH: &str = "--- /work/a.txt\n+++ /work/a.txt\n@@ -1,1 +1,1 @@\n-a\n+b\n";

    fn file_patch(texts_omitted: bool) -> FilePatch {
        FilePatch {
            path: "/work/a.txt".into(),
            patch: PATCH.into(),
            added: 1,
            removed: 1,
            cut: false,
            positions: true,
            texts_omitted,
        }
    }

    fn thought() -> Thought {
        Thought {
            text: Some("Because the test fails.".into()),
            duration_ms: 6000,
            estimated_tokens: Some(240),
            meta: FoldMeta { more: false },
        }
    }

    fn plan() -> PlanPart {
        PlanPart {
            form: PlanForm::Markdown,
            plan_id: "toolu_09".into(),
            content: "# Plan\n".into(),
            path: None,
            meta: FoldMeta { more: false },
        }
    }

    fn todo() -> TodoList {
        TodoList {
            entries: vec![PlanEntry {
                content: "Write the test".into(),
                priority: Priority::Medium,
                status: EntryStatus::Pending,
                meta: EntryMeta {
                    active_form: Some("Writing the test".into()),
                    task_id: Some("1".into()),
                },
            }],
            meta: TodoMeta {
                session_id: Some("session-1".into()),
                counts: TodoCounts {
                    done: 0,
                    in_progress: 0,
                    all: 1,
                },
                more: false,
            },
        }
    }

    fn link() -> ResourceLink {
        ResourceLink {
            link: LinkType::ResourceLink,
            uri: "file:///work/report.md".into(),
            name: "report.md".into(),
            mime_type: Some("text/markdown".into()),
            title: None,
            size: Some(12),
            meta: LinkMeta {
                relative_path: "report.md".into(),
                more: false,
            },
        }
    }

    fn notice() -> Notice {
        Notice {
            title: "The branch is behind.".into(),
            severity: NoticeSeverity::Info,
            meta: NoticeMeta {
                source: "sandbox".into(),
                more: false,
                cli: None,
            },
        }
    }

    /// A tool call whose every string a program could write, but its id, is
    /// "s3cr3t-…".
    fn tool_call_with_secret_strings() -> ToolCall {
        ToolCall {
            tool_call_id: "toolu_01".into(),
            title: "s3cr3t-title".into(),
            kind: ToolKind::Edit,
            status: ToolStatus::Completed,
            raw_input: Some(json!({"file_path": "/s3cr3t/a.txt", "content": "s3cr3t-content"})),
            raw_output: Some(json!("s3cr3t-raw-output")),
            content: vec![
                ToolCallContent::Diff(Diff {
                    path: "/s3cr3t/a.txt".into(),
                    old_text: Some("s3cr3t-old\n".into()),
                    new_text: "s3cr3t-new\n".into(),
                }),
                ToolCallContent::Content {
                    content: ContentBlock::Text {
                        text: "s3cr3t-output".into(),
                    },
                },
            ],
            locations: vec![Location {
                path: "/s3cr3t/a.txt".into(),
                line: Some(1),
            }],
            meta: ToolCallMeta {
                tool: "s3cr3t-tool".into(),
                more: false,
                ended_with_turn: true,
                diffs: vec![FilePatch {
                    path: "/s3cr3t/a.txt".into(),
                    patch: "@@ -1,1 +1,1 @@\n-s3cr3t-old\n+s3cr3t-new\n".into(),
                    added: 1,
                    removed: 1,
                    cut: false,
                    positions: true,
                    texts_omitted: false,
                }],
                more_files: Some(2),
                diffs_folded: Some(DiffsFolded {
                    files: 3,
                    added: 40,
                    removed: 1,
                }),
                sub_agent: Some(SubAgent {
                    tool_uses: 4,
                    duration_ms: 900,
                }),
            },
        }
    }

    /// One part of every kind whose every string a program could write, but
    /// its ids, is "s3cr3t-…".
    fn every_part_with_secret_strings() -> Vec<Part> {
        vec![
            Part::Thought(Thought {
                text: Some("s3cr3t-thought".into()),
                duration_ms: 6000,
                estimated_tokens: Some(240),
                meta: FoldMeta { more: false },
            }),
            Part::ToolCall(tool_call_with_secret_strings()),
            Part::Plan(PlanPart {
                form: PlanForm::Markdown,
                plan_id: "toolu_09".into(),
                content: "# s3cr3t-plan\n".into(),
                path: Some("/s3cr3t/plan.md".into()),
                meta: FoldMeta { more: false },
            }),
            Part::Todo(TodoList {
                entries: vec![PlanEntry {
                    content: "s3cr3t-entry".into(),
                    priority: Priority::High,
                    status: EntryStatus::InProgress,
                    meta: EntryMeta {
                        active_form: Some("s3cr3t-active-form".into()),
                        task_id: Some("1".into()),
                    },
                }],
                meta: TodoMeta {
                    session_id: Some("s3cr3t-session".into()),
                    counts: TodoCounts {
                        done: 0,
                        in_progress: 1,
                        all: 1,
                    },
                    more: false,
                },
            }),
            Part::Artifact(ResourceLink {
                link: LinkType::ResourceLink,
                uri: "file:///s3cr3t/report.md".into(),
                name: "s3cr3t-report.md".into(),
                mime_type: Some("text/s3cr3t".into()),
                title: Some("s3cr3t-title".into()),
                size: Some(12),
                meta: LinkMeta {
                    relative_path: "s3cr3t/report.md".into(),
                    more: false,
                },
            }),
            Part::Notice(Notice {
                title: "s3cr3t-sentence".into(),
                severity: NoticeSeverity::Warning,
                meta: NoticeMeta {
                    source: "s3cr3t-source".into(),
                    more: false,
                    cli: None,
                },
            }),
        ]
    }

    #[test]
    fn a_tool_call_is_written_in_acp_s_names() {
        let call = ToolCall {
            tool_call_id: "toolu_01".into(),
            title: "cargo test".into(),
            kind: ToolKind::Execute,
            status: ToolStatus::InProgress,
            raw_input: Some(json!({"command": "cargo test"})),
            raw_output: None,
            content: vec![
                ToolCallContent::Diff(Diff {
                    path: "/work/a.txt".into(),
                    old_text: None,
                    new_text: "x\n".into(),
                }),
                ToolCallContent::Content {
                    content: ContentBlock::Text { text: "ok".into() },
                },
            ],
            locations: vec![Location {
                path: "/work/a.txt".into(),
                line: Some(1),
            }],
            meta: ToolCallMeta {
                tool: "Bash".into(),
                more: false,
                ended_with_turn: false,
                diffs: vec![],
                more_files: None,
                diffs_folded: None,
                sub_agent: None,
            },
        };
        let value = serde_json::to_value(&call).unwrap();
        assert_eq!(
            value,
            json!({
                "toolCallId": "toolu_01", "title": "cargo test", "kind": "execute", "status": "in_progress",
                "rawInput": {"command": "cargo test"},
                "content": [
                    {"type": "diff", "path": "/work/a.txt", "oldText": null, "newText": "x\n"},
                    {"type": "content", "content": {"type": "text", "text": "ok"}}
                ],
                "locations": [{"path": "/work/a.txt", "line": 1}],
                "_meta": {"tool": "Bash", "more": false}
            })
        );
        assert_eq!(serde_json::from_value::<ToolCall>(value).unwrap(), call);
    }

    #[test]
    fn an_execute_call_may_carry_diffs_more_files_and_a_folded_sum() {
        let call = ToolCall {
            kind: ToolKind::Execute,
            status: ToolStatus::Completed,
            content: vec![],
            locations: vec![],
            raw_input: None,
            raw_output: None,
            tool_call_id: "toolu_02".into(),
            title: "cat >> calc.py".into(),
            meta: ToolCallMeta {
                tool: "Bash".into(),
                more: false,
                ended_with_turn: false,
                diffs: vec![file_patch(false)],
                more_files: Some(2),
                diffs_folded: Some(DiffsFolded {
                    files: 3,
                    added: 40,
                    removed: 1,
                }),
                sub_agent: None,
            },
        };
        let value = serde_json::to_value(&call).unwrap();
        assert_eq!(
            value["_meta"],
            json!({"tool": "Bash", "more": false,
                "diffs": [{"path": "/work/a.txt", "patch": PATCH,
                           "added": 1, "removed": 1, "cut": false, "positions": true}],
                "moreFiles": 2, "diffsFolded": {"files": 3, "added": 40, "removed": 1}})
        );
        assert_eq!(serde_json::from_value::<ToolCall>(value).unwrap(), call);
    }

    #[test]
    fn each_part_kind_is_written_as_the_design_shows() {
        // One literal per kind; each JSON compared whole, and each read back equal.
        let written = serde_json::to_value(file_patch(true)).unwrap();
        assert_eq!(
            written,
            json!({
            "path": "/work/a.txt", "patch": PATCH,
            "added": 1, "removed": 1, "cut": false, "positions": true, "textsOmitted": true})
        );
        assert_eq!(
            serde_json::from_value::<FilePatch>(written).unwrap(),
            file_patch(true)
        );
        let written = serde_json::to_value(thought()).unwrap();
        assert_eq!(
            written,
            json!({
            "text": "Because the test fails.", "durationMs": 6000, "estimatedTokens": 240, "_meta": {"more": false}})
        );
        assert_eq!(
            serde_json::from_value::<Thought>(written).unwrap(),
            thought()
        );
        let written = serde_json::to_value(plan()).unwrap();
        assert_eq!(
            written,
            json!({
            "type": "markdown", "planId": "toolu_09", "content": "# Plan\n", "path": null, "_meta": {"more": false}})
        );
        assert_eq!(serde_json::from_value::<PlanPart>(written).unwrap(), plan());
        let written = serde_json::to_value(todo()).unwrap();
        assert_eq!(
            written,
            json!({
            "entries": [{"content": "Write the test", "priority": "medium", "status": "pending",
                         "_meta": {"activeForm": "Writing the test", "taskId": "1"}}],
            "_meta": {"sessionId": "session-1", "counts": {"done": 0, "inProgress": 0, "all": 1}, "more": false}})
        );
        assert_eq!(serde_json::from_value::<TodoList>(written).unwrap(), todo());
        let written = serde_json::to_value(link()).unwrap();
        assert_eq!(
            written,
            json!({
            "type": "resource_link", "uri": "file:///work/report.md", "name": "report.md",
            "mimeType": "text/markdown", "size": 12, "_meta": {"relativePath": "report.md", "more": false}})
        );
        assert_eq!(
            serde_json::from_value::<ResourceLink>(written).unwrap(),
            link()
        );
        let written = serde_json::to_value(notice()).unwrap();
        assert_eq!(
            written,
            json!({
            "title": "The branch is behind.", "severity": "info", "_meta": {"source": "sandbox", "more": false}})
        );
        assert_eq!(serde_json::from_value::<Notice>(written).unwrap(), notice());
    }

    #[test]
    fn the_kinds_have_the_design_s_words() {
        let words: Vec<&str> = PartKind::ALL.iter().map(|k| k.as_str()).collect();
        assert_eq!(
            words,
            [
                "text",
                "thought",
                "tool_call",
                "plan",
                "todo",
                "artifact",
                "notice",
                "approval",
                "ask",
                "step",
                "task"
            ]
        );
        for kind in PartKind::ALL {
            assert_eq!(serde_json::to_value(kind).unwrap(), json!(kind.as_str()));
        }
    }

    #[test]
    fn a_part_reads_back_by_its_kind() {
        for part in [
            Part::Thought(thought()),
            Part::Plan(plan()),
            Part::Todo(todo()),
            Part::Artifact(link()),
            Part::Notice(notice()),
        ] {
            let value = part.to_value().unwrap();
            assert_eq!(Part::from_value(part.kind(), value).unwrap(), part);
        }
        assert_eq!(
            Part::from_value(PartKind::Text, json!({})),
            Err(PartError::TextHasNoPart)
        );
        let wrong = Part::from_value(PartKind::Plan, json!({"title": "s3cr3t-text"})).unwrap_err();
        assert_eq!(wrong, PartError::Shape("plan"));
        assert!(!wrong.to_string().contains("s3cr3t"));
    }

    #[test]
    fn a_part_s_debug_holds_no_text() {
        // Every string a program could write is "s3cr3t-…" in these literals.
        for part in every_part_with_secret_strings() {
            let shown = format!("{part:?}");
            assert!(!shown.contains("s3cr3t"), "{shown}");
        }
        let shown = format!("{:?}", Part::ToolCall(tool_call_with_secret_strings()));
        assert!(
            shown.contains("toolu_01") && shown.contains("completed"),
            "{shown}"
        );
    }

    #[test]
    fn a_tool_call_s_inner_debugs_hold_no_text_or_path() {
        // The call's Debug prints counts, so it never reaches these: each is
        // formatted on its own.
        let call = tool_call_with_secret_strings();
        let ToolCallContent::Diff(diff) = &call.content[0] else {
            panic!("the first item is the diff");
        };
        let ToolCallContent::Content { content: block } = &call.content[1] else {
            panic!("the second item is the output");
        };
        let shown = [
            format!("{diff:?}"),
            format!("{block:?}"),
            format!("{:?}", call.content[0]),
            format!("{:?}", call.content[1]),
            format!("{:?}", call.locations[0]),
            format!("{:?}", call.meta.diffs[0]),
        ];
        for one in shown {
            assert!(!one.contains("s3cr3t"), "{one}");
        }
    }

    /// Every variant of a unit enum, in its order: serde's derive reads a
    /// variant by its index too, and refuses an index past the last. At most
    /// 256, so an enum that reads every index ends the loop all the same.
    fn every<T: serde::de::DeserializeOwned>() -> Vec<T> {
        (0_u32..=255)
            .map_while(|index| {
                let at = serde::de::value::U32Deserializer::<serde::de::value::Error>::new(index);
                T::deserialize(at).ok()
            })
            .collect()
    }

    #[test]
    fn a_tool_kind_s_and_a_status_s_word_is_serde_s() {
        let kinds = [
            ToolKind::Read,
            ToolKind::Edit,
            ToolKind::Delete,
            ToolKind::Move,
            ToolKind::Search,
            ToolKind::Execute,
            ToolKind::Think,
            ToolKind::Fetch,
            ToolKind::SwitchMode,
            ToolKind::Other,
        ];
        let statuses = [
            ToolStatus::Pending,
            ToolStatus::InProgress,
            ToolStatus::Completed,
            ToolStatus::Failed,
        ];
        // A kind or a status added to its enum fails here until it is listed.
        assert_eq!(kinds.to_vec(), every::<ToolKind>());
        assert_eq!(statuses.to_vec(), every::<ToolStatus>());
        for kind in kinds {
            assert_eq!(serde_json::to_value(kind).unwrap(), json!(kind.word()));
        }
        for status in statuses {
            assert_eq!(serde_json::to_value(status).unwrap(), json!(status.word()));
        }
    }

    #[test]
    fn a_to_do_list_counts_its_entries() {
        let entry = |status| PlanEntry {
            content: "Write the test".into(),
            priority: Priority::Medium,
            status,
            meta: EntryMeta {
                active_form: None,
                task_id: None,
            },
        };
        let mut list = todo();
        list.entries = vec![
            entry(EntryStatus::Completed),
            entry(EntryStatus::InProgress),
            entry(EntryStatus::Pending),
            entry(EntryStatus::Completed),
        ];
        assert_eq!(
            list.counts(),
            TodoCounts {
                done: 2,
                in_progress: 1,
                all: 4,
            }
        );
    }

    #[test]
    fn a_tool_call_runs_while_pending_or_in_progress() {
        let running: Vec<bool> = [
            ToolStatus::Pending,
            ToolStatus::InProgress,
            ToolStatus::Completed,
            ToolStatus::Failed,
        ]
        .into_iter()
        .map(ToolStatus::is_running)
        .collect();
        assert_eq!(running, [true, true, false, false]);
    }

    fn approval() -> Approval {
        Approval {
            subject: ApprovalSubject::ActionRun {
                id: ActionRunId(uuid::Uuid::from_u128(7)),
                plan_digest: Some("sha256:ab12".into()),
            },
            title: "Merge octo/alpha#12".into(),
            summary: "Merges the branch into main.".into(),
            state: ApprovalState::Waiting,
            deadline: Some(
                chrono::DateTime::parse_from_rfc3339("2026-12-24T10:00:00Z")
                    .unwrap()
                    .with_timezone(&chrono::Utc),
            ),
            meta: FoldMeta { more: false },
        }
    }

    fn ask(question: &str) -> Ask {
        Ask {
            question: question.into(),
            state: AskState::Waiting,
            meta: FoldMeta { more: false },
        }
    }

    fn step_part() -> StepPart {
        StepPart {
            run_id: FlowRunId(uuid::Uuid::from_u128(8)),
            step: "review".into(),
            kind: "agent".into(),
            state: StepState::Running,
            attempt: 1,
            note: None,
            meta: FoldMeta { more: false },
        }
    }

    fn task_part() -> TaskPart {
        TaskPart {
            intent_id: IntentId(uuid::Uuid::from_u128(9)),
            title: "Add the export button".into(),
            state: IntentState::Queued,
            meta: FoldMeta { more: false },
        }
    }

    #[test]
    fn the_new_parts_round_trip() {
        let flow_step = Approval {
            subject: ApprovalSubject::FlowStep {
                run_id: FlowRunId(uuid::Uuid::from_u128(10)),
                step: "deploy".into(),
            },
            deadline: None,
            ..approval()
        };
        for part in [
            Part::Approval(approval()),
            Part::Approval(flow_step),
            Part::Ask(ask("Which branch?")),
            Part::Step(step_part()),
            Part::Task(task_part()),
        ] {
            let value = part.to_value().unwrap();
            assert!(!value.to_string().contains("null"), "{value}");
            assert_eq!(Part::from_value(part.kind(), value).unwrap(), part);
        }
        assert_eq!(
            serde_json::to_value(approval()).unwrap()["subject"],
            json!({"type": "action_run", "id": "00000000-0000-0000-0000-000000000007", "planDigest": "sha256:ab12"})
        );
        assert_eq!(
            serde_json::to_value(step_part()).unwrap(),
            json!({"runId": "00000000-0000-0000-0000-000000000008", "step": "review", "kind": "agent",
                   "state": "running", "attempt": 1, "_meta": {"more": false}})
        );
    }

    #[test]
    fn an_unknown_kind_word_reads_as_unknown() {
        assert_eq!(
            serde_json::from_str::<PartKind>("\"chart\"").unwrap(),
            PartKind::Unknown
        );
        assert_eq!(
            serde_json::from_str::<PartKind>("\"approval\"").unwrap(),
            PartKind::Approval
        );
        assert_eq!(PartKind::Unknown.as_str(), "unknown");
    }

    #[test]
    fn all_leaves_unknown_out() {
        assert!(!PartKind::ALL.contains(&PartKind::Unknown));
        assert_eq!(PartKind::ALL.len(), 11);
        assert_eq!(
            Part::from_value(PartKind::Unknown, json!({})),
            Err(PartError::Shape("unknown"))
        );
    }

    #[test]
    fn a_message_of_an_unknown_kind_still_reads() {
        let message: crate::agent::ChatMessage = serde_json::from_str(
            r#"{"id":"0b4f6c2e-7a19-4d83-9e5a-1c6d8f2b3a47","agent_id":"5e2a9d71-3c48-4f06-8b1e-9a7c4d2f6e15","seq":3,"role":"assistant","text":"A chart","created_at":"2026-11-24T09:30:00Z","kind":"chart","part":{"series":[]}}"#,
        )
        .unwrap();
        assert_eq!(message.kind, Some(PartKind::Unknown));
        assert_eq!(
            message.decoded_part(),
            Some(Err(PartError::Shape("unknown")))
        );
    }

    #[test]
    fn the_new_parts_print_no_text() {
        let secret = Approval {
            subject: ApprovalSubject::FlowStep {
                run_id: FlowRunId(uuid::Uuid::from_u128(10)),
                step: "s3cr3t-step".into(),
            },
            title: "s3cr3t-title".into(),
            summary: "s3cr3t-summary".into(),
            ..approval()
        };
        let step = StepPart {
            note: Some("s3cr3t-note".into()),
            ..step_part()
        };
        let task = TaskPart {
            title: "s3cr3t-title".into(),
            ..task_part()
        };
        for part in [
            Part::Approval(secret),
            Part::Ask(ask("secret-q s3cr3t")),
            Part::Step(step),
            Part::Task(task),
        ] {
            let shown = format!("{part:?}");
            assert!(
                !shown.contains("s3cr3t") && !shown.contains("secret-q"),
                "{shown}"
            );
        }
    }
}
