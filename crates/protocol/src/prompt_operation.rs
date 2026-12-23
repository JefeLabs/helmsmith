//! Prompt-based operations on the wire: a prompt a person or a plugin writes to
//! run on records, what a call of one is given and answers, and the caps that
//! bound them.
//!
//! An operation is each daemon's own: it is listed, called and kept by the
//! daemon of the runtime shown. The daemon logs an operation or a call by id,
//! kind and counts only, so nothing here is printed with its prompt, its
//! label or a record's text.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::agent::{AgentProgram, Effort};
use crate::ids::{AgentId, AlertId, IntentId, OperationCallId, RepoId};
use crate::plugin::RecordRef;

/// The most prompt-based operations one person keeps on a daemon.
pub const MAX_OPERATIONS: usize = 200;
/// How many records an operation hands over unless its cap says otherwise.
pub const DEFAULT_RECORD_CAP: u32 = 2_000;
/// How many automatic runs a monitor's operation makes in 24 hours unless its cap
/// says otherwise.
pub const DEFAULT_RUN_CAP: u32 = 5;
/// The most a record cap may be.
pub const MAX_RECORD_CAP: u32 = 100_000;
/// The most a run cap may be.
pub const MAX_RUN_CAP: u32 = 1_000;
/// The most bytes of the file of records a call writes, whatever the cap.
pub const MAX_RECORDS_FILE_BYTES: u64 = 50 * 1024 * 1024;
/// The most records a call on a selection names.
pub const MAX_SELECTION: usize = 10_000;
/// The most automatic runs one daemon makes in 24 hours, whatever the caps say.
pub const AUTOMATIC_RUNS_A_DAY: u32 = 50;
/// The most automatic calls whose agent is starting or has a turn in flight, and the most
/// intents made by automatic calls being polished, each at once.
pub const AUTOMATIC_AT_ONCE: u32 = 3;
/// The most records a call keeps.
pub const MAX_CALL_RECORDS_KEPT: usize = 2_000;
/// The most records a call shows.
pub const MAX_CALL_RECORDS_SHOWN: usize = 20;

/// How many records an operation takes. The wire's own copy of the protocol's
/// enum (the protocol crate has no `schemars`), with the same names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OperationScope {
    /// One record.
    Row,
    /// The records selected in a view.
    Selection,
    /// The records of a view.
    Dataset,
}

/// What a call makes. The wire's own copy of the protocol's enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OperationOutcome {
    /// An agent that is sent the message (the default).
    #[default]
    Chat,
    /// An intent seeded with the message.
    Intent,
}

/// What an operation applies to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum OperationTarget {
    /// One resource of one plugin.
    Resource { plugin_id: String, resource: String },
    /// Every resource of a shape.
    Shape { shape: String },
}

/// What an operation applies to and how many records it takes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OperationAppliesTo {
    pub target: OperationTarget,
    pub scope: OperationScope,
}

/// A cap set closer to where it applies: `"default"` (the daemon's default,
/// read at each call), `"no_limit"` or `{"limit": n}`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CapSetting {
    #[default]
    Default,
    NoLimit,
    Limit(u32),
}

/// A person's operation as `POST` and `PUT` take it. A key that is not here is
/// refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct NewPromptOperation {
    pub label: String,
    pub applies_to: OperationAppliesTo,
    pub prompt: String,
    #[serde(default)]
    pub outcome: OperationOutcome,
    /// The repository its agent works in; none: chosen at each call.
    #[serde(default)]
    pub repository: Option<RepoId>,
    /// None: this daemon's default program, read at the call.
    #[serde(default)]
    pub program: Option<AgentProgram>,
    /// A model of `program`'s; needs a program.
    #[serde(default)]
    pub model: Option<String>,
    /// The thinking level; needs a program.
    #[serde(default)]
    pub effort: Option<Effort>,
    /// How many records a call over a selection or a dataset takes.
    #[serde(default)]
    pub record_cap: CapSetting,
}

/// Where an operation comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum PromptOperationOrigin {
    /// A plugin's manifest declares it.
    Plugin { plugin_id: String },
    /// A person made it.
    User,
}

/// A prompt-based operation, as this daemon lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PromptOperation {
    /// A person's: a new UUID. A plugin's: `<plugin id>:<operation id>`.
    pub id: String,
    pub origin: PromptOperationOrigin,
    pub label: String,
    pub applies_to: OperationAppliesTo,
    pub prompt: String,
    pub outcome: OperationOutcome,
    pub repository: Option<RepoId>,
    pub program: Option<AgentProgram>,
    pub model: Option<String>,
    pub effort: Option<Effort>,
    pub record_cap: CapSetting,
}

/// What a call is on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum CallTarget {
    /// One record (`row`) or the selected ones (`selection`), in the view's order.
    Records {
        plugin_id: String,
        resource: String,
        ids: Vec<String>,
    },
    /// The records of a resource's view, with its query.
    View {
        plugin_id: String,
        resource: String,
        #[serde(default)]
        q: Option<String>,
        #[serde(default)]
        sort: Option<String>,
        #[serde(default)]
        filter: Option<serde_json::Value>,
        #[serde(default)]
        parent: Option<String>,
    },
    /// The records of a view over a shape: a role filter and `title` or `updated_at`.
    ShapeView {
        shape: String,
        #[serde(default)]
        filter: Option<serde_json::Value>,
        #[serde(default)]
        sort: Option<String>,
    },
    /// An alert's row.
    Alert { alert_id: AlertId },
}

/// `POST /v1/prompt-operations/{id}/calls`'s body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct OperationCallRequest {
    pub target: CallTarget,
    /// The repository its agent works in; none: as the operation and the records say.
    #[serde(default)]
    pub repository: Option<RepoId>,
    /// Compose the message and answer it without starting anything.
    #[serde(default)]
    pub preview: bool,
}

/// What `preview: true` answers: nothing is started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CallPreview {
    pub operation_id: String,
    pub repository: RepoId,
    /// The records handed over.
    pub records: u64,
    /// The records that match but are not handed over.
    pub left_out: u64,
    /// Whether the records go in a file (else in the message).
    pub records_in_file: bool,
    pub outcome: OperationOutcome,
    pub message: String,
}

/// Where a call is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CallState {
    /// Claimed, its agent or intent not made yet.
    Starting,
    /// Its agent has its message, or its intent is made.
    Started,
    /// An automatic run that did not start, with its reason.
    NotRun,
    /// It was refused after it began, with its reason.
    Failed,
    /// An alert's automatic call refused by the slot, tried again while its
    /// alert is open.
    Waiting,
}

/// Who made a call.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "by", rename_all = "snake_case")]
pub enum CallStarter {
    /// A person.
    Person,
    /// An alert: by hand from its row, or automatically when it opened.
    Alert {
        alert_id: AlertId,
        monitor_id: String,
        automatic: bool,
    },
}

/// One call of an operation, as `GET /v1/operation-calls` lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OperationCall {
    pub id: OperationCallId,
    pub operation_id: String,
    /// The operation's label when it was called.
    pub label: String,
    pub started_by: CallStarter,
    pub state: CallState,
    /// The operation's outcome when it was called.
    pub outcome: OperationOutcome,
    pub agent_id: Option<AgentId>,
    pub intent_id: Option<IntentId>,
    /// The first records handed over, at most 20.
    pub records: Vec<RecordRef>,
    pub record_count: u64,
    pub left_out: u64,
    /// Why it was not run or failed.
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

/// `GET /v1/operation-calls`'s query: newest first, `limit` 1 to 200 (50).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OperationCallsQuery {
    #[serde(default)]
    pub agent: Option<AgentId>,
    #[serde(default)]
    pub alert: Option<AlertId>,
    #[serde(default)]
    pub monitor: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
}

/// The caps' defaults of this daemon; `null` is no limit. Both members are
/// required on `PUT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OperationCaps {
    #[serde(deserialize_with = "Option::deserialize")]
    pub record_cap: Option<u32>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub run_cap: Option<u32>,
}

/// A monitor's operation, as `PUT …/on-alert` takes it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct OnAlert {
    pub operation_id: String,
    /// How many automatic runs it makes in 24 hours.
    #[serde(default)]
    pub run_cap: CapSetting,
}

/// A monitor's operation with what its runs have done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MonitorFollowUp {
    pub monitor_id: String,
    pub on_alert: OnAlert,
    /// Its automatic runs in the last 24 hours.
    pub runs_last_day: u32,
    /// Why its runs would not start now, when they would not.
    pub note: Option<String>,
}
