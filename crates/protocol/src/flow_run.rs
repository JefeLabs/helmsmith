//! A flow's run on an intent: its state, each step's attempts, what waits on
//! the person, and the integration copies it works in. The flow itself stays
//! opaque JSON on the wire; these shapes are Helmsmith's own.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::ids::{AgentId, FlowRunId, IntentId};

/// Where a run is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Running,
    NeedsYou,
    Done,
    Failed,
    Stopped,
}

/// Where a step, or one attempt of it, is. `not_reached` is a step no edge
/// chose before the run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Waiting,
    Running,
    NeedsYou,
    Done,
    Failed,
    NotReached,
}

/// Why a step waits on the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum NeedsYouReason {
    Approval,
    MergeConflict,
    PublicRepository,
    Agent,
}

/// One thing of a run that waits on the person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct NeedsYouItem {
    pub step: String,
    pub reason: NeedsYouReason,
    pub message: String,
}

/// An approval a step waits on: since when, until when, whose it is and the
/// fields the person may fill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ApprovalWaiting {
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub since: DateTime<Utc>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub deadline: Option<DateTime<Utc>>,
    pub role: String,
    pub fields: Vec<String>,
}

/// One attempt of a step: its state, its times and the name of the error it
/// ended with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StepAttempt {
    pub attempt: u32,
    pub state: StepState,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub started_at: Option<DateTime<Utc>>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub ended_at: Option<DateTime<Utc>>,
    pub error_name: Option<String>,
}

/// One step of a run's flow, as its last attempt left it (`attempt` 0 before
/// its first), with every attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FlowRunStep {
    pub id: String,
    /// flow-spec's kind of the step (`agent`, `gate`, …).
    pub kind: String,
    pub state: StepState,
    pub attempt: u32,
    pub intent_id: Option<IntentId>,
    pub agent_id: Option<AgentId>,
    pub error_name: Option<String>,
    pub error_message: Option<String>,
    /// The first 2,000 characters of the step's last output.
    pub output_preview: Option<String>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub started_at: Option<DateTime<Utc>>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub ended_at: Option<DateTime<Utc>>,
    /// Why the step waits, or how its last attempt ended, in a sentence.
    pub note: Option<String>,
    pub attempts: Vec<StepAttempt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<ApprovalWaiting>,
}

/// One integration copy of a run: its folder's name, its branch and the
/// branch its changes are counted against, and whether it was removed, or
/// kept with a sentence, when the intent was resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RunCopy {
    pub name: String,
    pub branch: String,
    pub base: String,
    pub removed: bool,
    pub kept: Option<String>,
}

/// `GET /v1/flow-runs/{id}`: a run. `nodes` is every step's full output,
/// sent only when asked for (`?nodes=1`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FlowRun {
    pub id: FlowRunId,
    pub intent_id: IntentId,
    pub goal_id: Option<String>,
    pub flow_id: String,
    pub revision: String,
    pub state: RunState,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::date_time")
    )]
    pub started_at: DateTime<Utc>,
    #[cfg_attr(
        feature = "schema",
        schemars(schema_with = "crate::schema_helpers::opt_date_time")
    )]
    pub ended_at: Option<DateTime<Utc>>,
    /// The run's branch, in every repository of its intent.
    pub branch: Option<String>,
    pub steps: Vec<FlowRunStep>,
    pub needs_you: Vec<NeedsYouItem>,
    /// The flow's output, once the run is done.
    pub output: Option<Value>,
    /// Why the run failed, in a sentence.
    pub failure: Option<String>,
    /// The step executions the run has made, of its 200.
    pub executions: u32,
    pub copies: Vec<RunCopy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nodes: Option<Map<String, Value>>,
}

/// `GET /v1/flow-runs?intent={id}`: an intent's runs, newest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FlowRunList {
    pub runs: Vec<FlowRun>,
}

/// A person's answer to an approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum StepDecision {
    Approve,
    Reject,
}

/// How a merge conflict on a step goes on: the step's agent is asked to
/// merge, or the person merged it by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum MergeHow {
    AskAgent,
    MergedByMe,
}

/// `POST /v1/intents/{id}/flow-run`: the flow to run, the revision it was
/// read at (`null` for the current one), and the goal it runs under (none
/// yet).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StartFlowRunRequest {
    pub flow_id: String,
    pub revision: Option<String>,
    pub goal_id: Option<String>,
}

/// `POST /v1/flow-runs/{id}/retry`: the failed step to try again from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RetryFlowRunRequest {
    pub step: String,
}

/// `POST /v1/flow-runs/{id}/steps/{step}/decision`: the person's answer to
/// an approval, and their guidance by field, at most 4,000 characters in
/// all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StepDecisionRequest {
    pub decision: StepDecision,
    #[serde(default)]
    pub steering: std::collections::BTreeMap<String, String>,
}

/// `POST /v1/flow-runs/{id}/steps/{step}/merge`: how a merge conflict goes
/// on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct StepMergeRequest {
    pub how: MergeHow,
}

/// `GET` and `PUT /v1/settings/flow-runs`: how many agent steps of one run
/// work at once (1 to 16; 4 when not set). A ready agent step past it
/// waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FlowRunSettings {
    pub agents_at_once: u32,
}

impl Default for FlowRunSettings {
    fn default() -> Self {
        FlowRunSettings { agents_at_once: 4 }
    }
}

/// `POST /v1/flow-runs/{id}/pull-request`: the run's branch in one of its
/// repositories, by the copy's name, delivered as a draft pull request. A
/// repository that is (or may be) public needs `public_acknowledged`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct RunPullRequest {
    pub repository: String,
    #[serde(default)]
    pub public_acknowledged: bool,
}

/// The answer to [`RunPullRequest`]: the pull request's address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RunPullRequestAnswer {
    pub url: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_run_s_words_are_snake_case() {
        let words = [
            serde_json::to_value(RunState::NeedsYou).unwrap(),
            serde_json::to_value(StepState::NotReached).unwrap(),
            serde_json::to_value(NeedsYouReason::MergeConflict).unwrap(),
            serde_json::to_value(StepDecision::Approve).unwrap(),
            serde_json::to_value(StepDecision::Reject).unwrap(),
            serde_json::to_value(MergeHow::AskAgent).unwrap(),
            serde_json::to_value(MergeHow::MergedByMe).unwrap(),
        ];
        assert_eq!(
            words,
            [
                json!("needs_you"),
                json!("not_reached"),
                json!("merge_conflict"),
                json!("approve"),
                json!("reject"),
                json!("ask_agent"),
                json!("merged_by_me")
            ]
        );
    }

    #[test]
    fn a_decision_reads_without_steering_and_refuses_what_it_does_not_know() {
        let read: StepDecisionRequest =
            serde_json::from_value(json!({"decision": "approve"})).unwrap();
        assert_eq!(
            (read.decision, read.steering.len()),
            (StepDecision::Approve, 0)
        );
        assert!(serde_json::from_value::<StepDecisionRequest>(
            json!({"decision": "approve", "note": "x"})
        )
        .is_err());
        assert!(
            serde_json::from_value::<RetryFlowRunRequest>(json!({"step": "a", "x": 1})).is_err()
        );
        assert_eq!(
            serde_json::to_value(StepMergeRequest {
                how: MergeHow::AskAgent
            })
            .unwrap(),
            json!({"how": "ask_agent"})
        );
    }

    #[test]
    fn a_step_without_an_approval_and_a_run_without_nodes_leave_them_out() {
        let step = FlowRunStep {
            id: "a".into(),
            kind: "agent".into(),
            state: StepState::Waiting,
            attempt: 0,
            intent_id: None,
            agent_id: None,
            error_name: None,
            error_message: None,
            output_preview: None,
            started_at: None,
            ended_at: None,
            note: None,
            attempts: Vec::new(),
            approval: None,
        };
        let run = FlowRun {
            id: FlowRunId::new(),
            intent_id: IntentId::new(),
            goal_id: None,
            flow_id: "demo".into(),
            revision: "r1".into(),
            state: RunState::Running,
            started_at: Utc::now(),
            ended_at: None,
            branch: None,
            steps: vec![step],
            needs_you: Vec::new(),
            output: None,
            failure: None,
            executions: 1,
            copies: Vec::new(),
            nodes: None,
        };
        let written = serde_json::to_value(&run).unwrap();
        assert!(written.get("nodes").is_none());
        assert!(written["steps"][0].get("approval").is_none());
        let back: FlowRun = serde_json::from_value(written).unwrap();
        assert_eq!(back, run);
    }
}
