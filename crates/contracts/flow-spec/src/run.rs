//! The shapes a run records, as flow-spec's schema artifact defines them:
//! the run's state that expressions read, a step's exit, a rejection, a
//! changed file, and an approval's request and answer.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::types::{number, present, SteeringInputSchema};

/// A run's state, which every expression of the flow reads. Its nullable
/// fields are written as `null`, never left out, as flow-spec's type
/// always has them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct FlowRunState {
    pub job_id: String,
    pub input: Value,
    pub output: String,
    pub nodes: Map<String, Value>,
    pub messages: Vec<Value>,
    #[serde(serialize_with = "number::serialize_map")]
    pub attempts: BTreeMap<String, f64>,
    pub last_exit: Option<NodeExit>,
    pub rejection_payload: Option<RejectionPayload>,
    pub steering: Vec<String>,
    pub cancel_requested: bool,
    pub cancel_reason: Option<String>,
    pub changed_files: Vec<ChangedFile>,
}

impl FlowRunState {
    /// A run's state at its start: its input, and nothing done yet.
    pub fn new(job_id: impl Into<String>, input: Value) -> Self {
        FlowRunState {
            job_id: job_id.into(),
            input,
            output: String::new(),
            nodes: Map::new(),
            messages: Vec::new(),
            attempts: BTreeMap::new(),
            last_exit: None,
            rejection_payload: None,
            steering: Vec::new(),
            cancel_requested: false,
            cancel_reason: None,
            changed_files: Vec::new(),
        }
    }

    /// The state as JSON, as expressions bind against it.
    pub fn to_value(&self) -> Value {
        // Every map here has string keys, so writing it cannot fail.
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// How a step ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct NodeExit {
    pub node_id: String,
    pub kind: ExitKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExitKind {
    Success,
    Error,
    Reject,
}

/// What a reject edge carries back to the step it retries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RejectionPayload {
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steering: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub findings: Option<Value>,
    #[serde(serialize_with = "number::serialize")]
    pub attempt: f64,
}

/// A file a run changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ChangedFile {
    pub id: String,
    pub repo: String,
    pub path: String,
    pub filename: String,
    pub change_kind: ChangeKind,
    pub status_code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_path: Option<String>,
    pub mime_type: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
    Copied,
    TypeChanged,
}

/// A step waiting on a person's decision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub kind: ApprovalKind,
    pub node_id: String,
    pub assignee_role: String,
    #[serde(serialize_with = "number::serialize")]
    pub sla_ms: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steering_inputs: Option<SteeringInputSchema>,
    pub content: String,
    #[serde(serialize_with = "number::serialize")]
    pub attempt: f64,
    pub changes: Vec<ChangedFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_summary: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ApprovalKind {
    Approval,
}

/// A person's decision on an approval.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ApprovalResume {
    pub decision: Decision,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub steering: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Approve,
    Reject,
}
