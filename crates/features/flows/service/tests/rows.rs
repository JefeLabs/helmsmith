mod common;

use common::*;
use helmsmith_flows_service::rows::runs::{
    FlowRunRows, NeedsYouRow, RawRun, RunRead, RunWrite, StepRow,
};
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_kernel::test_log::Log;
use helmsmith_protocol::flow_run::{NeedsYouReason, RunState, StepState};
use helmsmith_protocol::ids::{AgentId, FlowRunId, IntentId};
use sqlx::Row;

#[tokio::test]
async fn a_run_its_steps_and_its_state_are_saved_together() {
    let (store, intent) = store_with_intent().await;
    let run = run_row(intent);
    let steps = [
        step_row(&run, "t", 1, StepState::Done),
        step_row(&run, "a", 1, StepState::Running),
    ];
    store
        .save_run(RunWrite {
            run: &run,
            steps: &steps,
            state_json: "{\"v\":1}",
        })
        .await
        .must();
    let stored = store.stored_run(run.id).await.must().must();
    assert_eq!(
        (stored.run, stored.steps.len(), stored.state_json.as_str()),
        (run.clone(), 2, "{\"v\":1}")
    );
    assert_eq!(store.live_run_ids().await.must(), [run.id]);
    assert_eq!(store.live_run_of_intent(intent).await.must(), Some(run.id));
}

#[tokio::test]
async fn a_failed_write_stores_nothing_of_it() {
    // A step row naming an intent that does not exist fails the foreign key: the run's
    // new state and its other step rows are not stored either.
    let (store, intent) = store_with_intent().await;
    let run = run_row(intent);
    store
        .save_run(RunWrite {
            run: &run,
            steps: &[],
            state_json: "{\"v\":1}",
        })
        .await
        .must();
    let mut ended = run.clone();
    ended.state = RunState::Done;
    let mut bad = step_row(&run, "a", 1, StepState::Done);
    bad.intent_id = Some(IntentId::new());
    let good = step_row(&run, "b", 1, StepState::Done);
    assert!(store
        .save_run(RunWrite {
            run: &ended,
            steps: &[good, bad],
            state_json: "{}",
        })
        .await
        .is_err());
    let stored = store.stored_run(run.id).await.must().must();
    assert_eq!(
        (
            stored.run.state,
            stored.steps.len(),
            stored.state_json.as_str()
        ),
        (RunState::Running, 0, "{\"v\":1}")
    );
}

#[tokio::test]
async fn a_step_row_is_upserted_by_its_attempt() {
    let (store, intent) = store_with_intent().await;
    let mut run = run_row(intent);
    let mut first = step_row(&run, "a", 1, StepState::Running);
    first.started_at = Some(t("2026-12-29T10:00:00Z"));
    first.deadline_at = Some(t("2026-12-29T10:01:00Z"));
    first.input_text = Some("Do the thing.".into());
    save(&store, &run, &[first.clone()]).await;
    run.version = 1;
    first.state = StepState::Failed;
    first.error_name = Some("Timeout".into());
    first.error_message = Some("a ran past its time limit of 60000 ms.".into());
    first.ended_at = Some(t("2026-12-29T10:01:00Z"));
    first.stop_owed = true;
    first.version = 1;
    let mut second = step_row(&run, "a", 2, StepState::Waiting);
    second.retry_at = Some(t("2026-12-29T10:01:01Z"));
    second.note = Some("Waiting to try again.".into());
    second.input_text = Some("Do the thing.".into());
    save(&store, &run, &[first.clone(), second.clone()]).await;
    let stored = store.stored_run(run.id).await.must().must();
    assert_eq!(stored.steps, [first, second]);
    assert_eq!(stored.run.version, 1);
}

#[tokio::test]
async fn an_ended_run_is_not_live() {
    let (store, intent) = store_with_intent().await;
    let mut run = run_row(intent);
    run.state = RunState::Done;
    run.ended_at = Some(t("2026-12-29T10:05:00Z"));
    run.output_json = Some("\"made\"".into());
    save(&store, &run, &[]).await;
    assert!(store.live_run_ids().await.must().is_empty());
    assert_eq!(store.live_run_of_intent(intent).await.must(), None);
    let listed = store.runs_of_intent(intent).await.must();
    assert!(
        matches!(listed.as_slice(), [RunRead::Stored(s)] if s.run == run),
        "{listed:?}"
    );
}

#[tokio::test]
async fn runs_of_an_intent_are_newest_first() {
    let (store, intent) = store_with_intent().await;
    let mut older = run_row(intent);
    older.state = RunState::Stopped;
    older.ended_at = Some(t("2026-12-29T10:01:00Z"));
    let mut newer = run_row(intent);
    newer.started_at = t("2026-12-29T11:00:00Z");
    let mut middle = run_row(intent);
    middle.state = RunState::Failed;
    middle.started_at = t("2026-12-29T10:30:00Z");
    for run in [&older, &newer, &middle] {
        save(&store, run, &[]).await;
    }
    let ids: Vec<FlowRunId> = store
        .runs_of_intent(intent)
        .await
        .must()
        .iter()
        .map(|read| match read {
            RunRead::Stored(s) => s.run.id,
            RunRead::Unreadable(raw) => raw.id,
        })
        .collect();
    assert_eq!(ids, [newer.id, middle.id, older.id]);
    assert_eq!(store.live_run_ids().await.must(), [newer.id]);
}

/// A live run of `intent` whose `started_at` reads `not a time`, with its
/// step `a` running.
async fn corrupt_run(store: &Store, intent: IntentId) -> FlowRunId {
    let run = run_row(intent);
    save(store, &run, &[step_row(&run, "a", 1, StepState::Running)]).await;
    sqlx::query("UPDATE flow_runs SET started_at = 'not a time' WHERE id = ?")
        .bind(run.id.to_string())
        .execute(store.writer())
        .await
        .must();
    run.id
}

#[tokio::test]
async fn a_row_the_store_cannot_read_is_listed_as_unreadable() {
    let (store, intent) = store_with_intent().await;
    let (log, _capturing) = Log::capture();
    let id = corrupt_run(&store, intent).await;
    let expected = RawRun {
        id,
        intent_id: Some(intent),
        flow_id: Some("demo".into()),
        revision: Some("r1".into()),
        state: Some(RunState::Running),
        started_at: None,
        ended_at: None,
    };
    let listed = store.runs_of_intent(intent).await.must();
    assert!(
        matches!(listed.as_slice(), [RunRead::Unreadable(raw)] if *raw == expected),
        "{listed:?}"
    );
    let read = store.read_run(id).await.must();
    assert!(
        matches!(&read, Some(RunRead::Unreadable(raw)) if *raw == expected),
        "{read:?}"
    );
    let lines = log.lines(&id.to_string());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("WARN"), "{lines:?}");
    assert!(
        !lines[0].contains("not a time") && !lines[0].contains("demo"),
        "{lines:?}"
    );
    assert!(matches!(
        store.stored_run(id).await,
        Err(StoreError::Corrupt(_))
    ));
    assert_eq!(store.live_run_of_intent(intent).await.must(), Some(id));
}

/// Every column of the rows `query` reads for `id`, as text, in order.
async fn columns(store: &Store, query: &'static str, id: FlowRunId) -> Vec<Vec<Option<String>>> {
    sqlx::query(query)
        .bind(id.to_string())
        .fetch_all(store.reader())
        .await
        .must()
        .iter()
        .map(|row| {
            (0..row.len())
                .map(|i| {
                    row.try_get::<Option<String>, _>(i)
                        .or_else(|_| {
                            row.try_get::<Option<i64>, _>(i)
                                .map(|n| n.map(|n| n.to_string()))
                        })
                        .must()
                })
                .collect()
        })
        .collect()
}

#[tokio::test]
async fn stop_by_columns_stops_a_run_it_cannot_read() {
    let (store, intent) = store_with_intent().await;
    let id = corrupt_run(&store, intent).await;
    let run_cols = "SELECT id, intent_id, goal_id, flow_id, revision, flow_json, executions, \
                    started_at, output_json, failure FROM flow_runs WHERE id = ?";
    let step_cols = "SELECT run_id, step_id, attempt, state, intent_id, agent_id, error_name, \
                     error_message, output_text, output_json, started_at, ended_at, \
                     deadline_at, retry_at, needs_you_reason, needs_you_message, \
                     needs_you_since, note, input_text, version FROM flow_steps WHERE run_id = ?";
    let before = (
        columns(&store, run_cols, id).await,
        columns(&store, step_cols, id).await,
    );
    let now = t("2026-12-29T10:07:00Z");
    assert!(store.stop_by_columns(id, now).await.must());
    let after = (
        columns(&store, run_cols, id).await,
        columns(&store, step_cols, id).await,
    );
    assert_eq!(after, before);
    let changed = columns(
        &store,
        "SELECT state, ended_at, version FROM flow_runs WHERE id = ?",
        id,
    )
    .await;
    assert_eq!(
        changed,
        [vec![
            Some("stopped".to_owned()),
            Some(helmsmith_kernel::store::ts(now)),
            Some("1".to_owned())
        ]]
    );
    assert_eq!(store.owed_stops().await.must(), [(id, "a".to_owned(), 1)]);
    assert_eq!(store.live_run_of_intent(intent).await.must(), None);
    assert!(!store
        .stop_by_columns(id, t("2026-12-29T10:08:00Z"))
        .await
        .must());
    assert_eq!(
        columns(
            &store,
            "SELECT state, ended_at, version FROM flow_runs WHERE id = ?",
            id
        )
        .await,
        changed
    );
}

#[tokio::test]
async fn owed_stops_are_listed_in_ended_runs_too_and_cleared_one_by_one() {
    let (store, intent) = store_with_intent().await;
    let live = run_row(intent);
    let mut owed = step_row(&live, "a", 1, StepState::Failed);
    owed.stop_owed = true;
    save(&store, &live, &[owed]).await;
    let mut stopped = run_row(intent);
    stopped.state = RunState::Stopped;
    stopped.ended_at = Some(t("2026-12-29T10:02:00Z"));
    let mut other = step_row(&stopped, "b", 2, StepState::Failed);
    other.stop_owed = true;
    save(&store, &stopped, &[other]).await;
    let mut listed = store.owed_stops().await.must();
    listed.sort();
    let mut expected = vec![
        (live.id, "a".to_owned(), 1),
        (stopped.id, "b".to_owned(), 2),
    ];
    expected.sort();
    assert_eq!(listed, expected);
    store.clear_stop_owed(live.id, "a", 1).await.must();
    assert_eq!(
        store.owed_stops().await.must(),
        [(stopped.id, "b".to_owned(), 2)]
    );
}

#[tokio::test]
async fn a_step_row_keeps_its_input_and_version() {
    let (store, intent) = store_with_intent().await;
    let mut run = run_row(intent);
    run.version = 7;
    run.executions = 3;
    let mut row = step_row(&run, "a", 3, StepState::Running);
    row.input_text = Some("from a".into());
    row.stop_owed = true;
    row.agent_id = Some(AgentId::new());
    row.intent_id = Some(intent);
    row.output_text = Some("made".into());
    row.output_json = Some("{\"ok\":true}".into());
    save(&store, &run, &[row.clone()]).await;
    let stored = store.stored_run(run.id).await.must().must();
    assert_eq!(stored.steps, [row]);
    assert_eq!((stored.run.version, stored.run.executions), (7, 3));
}

#[tokio::test]
async fn every_needs_you_reason_and_state_reads_back() {
    let (store, intent) = store_with_intent().await;
    let run = run_row(intent);
    let reasons = [
        NeedsYouReason::Approval,
        NeedsYouReason::MergeConflict,
        NeedsYouReason::PublicRepository,
        NeedsYouReason::Agent,
    ];
    let states = [
        StepState::Waiting,
        StepState::Running,
        StepState::NeedsYou,
        StepState::Done,
        StepState::Failed,
        StepState::NotReached,
    ];
    let mut rows: Vec<StepRow> = Vec::new();
    for (i, reason) in reasons.into_iter().enumerate() {
        let mut row = step_row(&run, "n", u32::try_from(i + 1).must(), StepState::NeedsYou);
        row.needs_you = Some(NeedsYouRow {
            reason,
            message: format!("Which colour, {i}?"),
            since: t("2026-12-29T10:03:00Z"),
        });
        rows.push(row);
    }
    for (i, state) in states.into_iter().enumerate() {
        rows.push(step_row(&run, "s", u32::try_from(i + 1).must(), state));
    }
    save(&store, &run, &rows).await;
    assert_eq!(store.stored_run(run.id).await.must().must().steps, rows);
}

async fn save(store: &Store, run: &helmsmith_flows_service::rows::runs::RunRow, steps: &[StepRow]) {
    store
        .save_run(RunWrite {
            run,
            steps,
            state_json: "{}",
        })
        .await
        .must();
}
