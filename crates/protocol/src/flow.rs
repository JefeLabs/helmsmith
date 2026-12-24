//! The flows a runtime keeps: their list, one flow's record, and the
//! problems and reasons a flow is shown with. A flow itself is opaque JSON
//! on the wire: flow-spec's own file, never re-shaped here.

use serde::{Deserialize, Serialize};

/// The longest flow id.
pub const MAX_FLOW_ID_CHARS: usize = 63;
/// How many of a flow's step ids its summary lists.
pub const LISTED_STEPS: usize = 6;
/// The id rule's sentence.
pub const FLOW_ID_SENTENCE: &str =
    "A flow's id is lowercase letters, digits and hyphens, at most 63.";

/// Whether `text` is a flow's id: `^[a-z0-9][a-z0-9-]{0,62}$`. It is the
/// name of the flow's file and of its branch, so it can never be read by
/// git as an option or a path of more than one part.
pub fn is_flow_id(text: &str) -> bool {
    let bytes = text.as_bytes();
    let allowed = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    match bytes.split_first() {
        Some((first, rest)) => {
            bytes.len() <= MAX_FLOW_ID_CHARS
                && allowed(first)
                && rest.iter().all(|b| allowed(b) || *b == b'-')
        }
        None => false,
    }
}

/// Where a flow's shown version was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FlowPlace {
    /// META's default branch, as this computer has it.
    Main,
    /// `origin`'s default branch, fetched, a fast-forward of the local one.
    MainFetched,
    /// The flow's own branch `flows/<id>`, not merged yet.
    Branch,
    /// The runtime's own folder, outside any repository.
    Runtime,
}

/// Where new flows are kept on this runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FlowsKept {
    /// In META's `flows/` folder.
    Meta,
    /// In the runtime's own folder: there is no META.
    Runtime,
}

/// One flow in the list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FlowSummary {
    pub id: String,
    pub description: Option<String>,
    #[serde(rename = "where")]
    pub place: FlowPlace,
    /// `flows/<id>` while the flow is shown from its own branch.
    pub branch: Option<String>,
    /// The commit the flow was read from, or `runtime:` and a digest of a
    /// file in the runtime's folder.
    pub revision: String,
    pub valid: bool,
    /// The first problem's sentence, when it is not valid.
    pub problem: Option<String>,
    /// How many reasons it has not to run on this runtime.
    pub not_run: u32,
    /// Its branch removes it, and that is not merged yet.
    pub deleted: bool,
    /// This build does not understand part of it, so it is shown and never
    /// changed.
    pub read_only: bool,
    /// The ids of its first [`LISTED_STEPS`] steps, in the file's order. A
    /// step without an id is counted and not listed. An older daemon sends
    /// none.
    #[serde(default)]
    pub steps: Vec<String>,
    /// How many steps it has.
    #[serde(default)]
    pub step_count: u32,
}

/// A file or branch that could not be read as a flow, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UnreadableFlow {
    pub file: String,
    pub reason: String,
}

/// `GET /v1/flows`: the flows, by id, at most 200 of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FlowList {
    pub flows: Vec<FlowSummary>,
    /// How many more flows there are than were read.
    pub left_out: u32,
    pub unreadable: Vec<UnreadableFlow>,
    pub kept: FlowsKept,
}

/// The first problem found in a flow: its place (`flows[0].nodes[1]`) and
/// its sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FlowProblem {
    pub path: String,
    pub message: String,
}

/// One reason a flow will not run on this runtime: its id
/// (`agent-program-missing`, …), the step it belongs to (none for the flow
/// itself) and its sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FlowNotRun {
    pub id: String,
    pub step: Option<String>,
    pub message: String,
}

/// `GET /v1/flows/{id}`: one flow, as its file holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FlowRecord {
    pub flow: serde_json::Value,
    #[serde(rename = "where")]
    pub place: FlowPlace,
    pub branch: Option<String>,
    pub revision: String,
    pub problem: Option<FlowProblem>,
    pub not_run: Vec<FlowNotRun>,
    pub read_only: bool,
}

/// `PUT /v1/flows/{id}`: the flow, the revision it was read at (`null` for a
/// new flow), and whether a saved version that is not a valid flow may be
/// replaced, as a person confirmed. With `replace`, the base may be `null`
/// over such a version too: the confirmation is the act.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct SaveFlowRequest {
    pub flow: serde_json::Value,
    pub base_revision: Option<String>,
    #[serde(default)]
    pub replace: bool,
}

/// `DELETE /v1/flows/{id}`: the revision it was read at, or `null` for a
/// file the list names in `unreadable`, which has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct DeleteFlowRequest {
    pub base_revision: Option<String>,
}

/// A flows route's refusal: the daemon's `{ "error", "message" }`, for
/// `invalid_flow` the problem itself, and for `flow_not_runnable` its lines.
/// An older client reads it as the daemon's other error bodies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FlowErrorBody {
    pub error: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<FlowProblem>,
    /// For `flow_not_runnable`, every reason the flow cannot run here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_run: Option<Vec<FlowNotRun>>,
}

/// `POST /v1/flows/{id}/pull-request`: whether the person confirmed that the
/// flow may be visible to anyone. No body, or `{}`, is not confirmed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FlowPullRequest {
    #[serde(default)]
    pub public_acknowledged: bool,
}

/// The flow's pull request: its address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FlowPullRequestAnswer {
    pub url: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flow_id_rule() {
        let longest = "a".repeat(63);
        for good in [
            "a",
            "0",
            "a-b",
            "review-and-ship",
            "fetch",
            longest.as_str(),
        ] {
            assert!(is_flow_id(good), "{good}");
        }
        let too_long = "a".repeat(64);
        for bad in [
            "",
            "-a",
            "A",
            "a_b",
            "a.b",
            "a/b",
            "..",
            "é",
            too_long.as_str(),
        ] {
            assert!(!is_flow_id(bad), "{bad}");
        }
    }

    #[test]
    fn a_summary_without_steps_reads_as_none() {
        let list: FlowList = serde_json::from_value(serde_json::json!({
            "flows": [{"id": "a", "description": null, "where": "main", "branch": null,
                       "revision": "r", "valid": true, "problem": null, "not_run": 0,
                       "deleted": false, "read_only": false}],
            "left_out": 0, "unreadable": [], "kept": "meta"
        }))
        .unwrap();
        assert_eq!(
            (list.flows[0].steps.clone(), list.flows[0].step_count),
            (Vec::<String>::new(), 0)
        );
    }

    #[test]
    fn a_refusal_without_lines_writes_none() {
        let body = FlowErrorBody {
            error: "flow_changed".into(),
            message: "This flow changed since it was read.".into(),
            problem: None,
            not_run: None,
        };
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({"error": "flow_changed", "message": "This flow changed since it was read."})
        );
    }
}
