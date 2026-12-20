//! What the tests of flow runs share: a store with an intent, and the rows
//! of a run.

use chrono::{DateTime, Utc};
use helmsmith_flows_service::rows::runs::{RunRow, StepRow};
use helmsmith_intents_service::rows::intents::IntentRows;
use helmsmith_kernel::store::{fixtures, Store};
use helmsmith_protocol::flow_run::{RunState, StepState};
use helmsmith_protocol::ids::{FlowRunId, IntentId};
use helmsmith_protocol::intent::IntentState;
use helmsmith_repositories_service::rows::repos::RepoRows;

use super::Must;

/// A time, from its RFC 3339 text.
pub fn t(text: &str) -> DateTime<Utc> {
    fixtures::t(text)
}

/// An in-memory store holding the repository `shop-web` and a complete
/// intent of it, `show-hometowns`.
pub async fn store_with_intent() -> (Store, IntentId) {
    let store = Store::open_in_memory().await.must();
    let repo = fixtures::repo("/tmp/shop-web");
    store.insert_repo(&repo).await.must();
    let mut intent = fixtures::intent(repo.id, "show-hometowns");
    intent.state = IntentState::Complete;
    store
        .insert_intent(&intent, &fixtures::version(&intent, 1))
        .await
        .must();
    (store, intent.id)
}

/// A run of `intent`, `running`, with an empty flow, begun at
/// 2026-12-29T10:00:00Z.
pub fn run_row(intent: IntentId) -> RunRow {
    RunRow {
        id: FlowRunId::new(),
        intent_id: intent,
        goal_id: None,
        flow_id: "demo".into(),
        revision: "r1".into(),
        flow_json: "{}".into(),
        state: RunState::Running,
        executions: 0,
        started_at: t("2026-12-29T10:00:00Z"),
        ended_at: None,
        output_json: None,
        failure: None,
        version: 0,
    }
}

/// Attempt `attempt` of step `step` of `run`, in `state`, with nothing
/// else.
pub fn step_row(run: &RunRow, step: &str, attempt: u32, state: StepState) -> StepRow {
    StepRow {
        run_id: run.id,
        step_id: step.into(),
        attempt,
        state,
        intent_id: None,
        agent_id: None,
        error_name: None,
        error_message: None,
        output_text: None,
        output_json: None,
        started_at: None,
        ended_at: None,
        deadline_at: None,
        retry_at: None,
        needs_you: None,
        note: None,
        input_text: None,
        stop_owed: false,
        version: run.version,
    }
}
