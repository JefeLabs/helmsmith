//! A person's prompt-based operations and a plugin's, listed, made, changed,
//! deleted and checked, through the operation service over a real plugin
//! manager (`common/operations.rs`).

mod common;
#[path = "common/operations.rs"]
mod operations_support;

use chrono::Utc;
use operations_support::{
    dataset_op, ops_fixture, ops_fixture_on, ops_fixture_with_programs, row_op,
};
use smithagents_core::agent::{AgentProgram, INVALID_MODEL};
use smithagents_core::event::EventKind;
use smithagents_core::ids::RepoId;
use smithagents_core::prompt_operation::{
    CapSetting, NewPromptOperation, OnAlert, OperationTarget, PromptOperationOrigin,
};
use smithagents_server::operations::OperationError;
use smithagents_server::store::Store;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::SqlitePool;

fn with_target(mut new: NewPromptOperation, target: OperationTarget) -> NewPromptOperation {
    new.applies_to.target = target;
    new
}

#[tokio::test]
async fn a_person_s_operation_is_made_listed_changed_and_deleted() {
    let fx = ops_fixture().await;
    let ops = fx.operations();
    let made = ops
        .create(row_op("Triage", "Triage {row.reference}: {row.title}"))
        .await
        .unwrap();
    assert_eq!(made.origin, PromptOperationOrigin::User);
    let changed = ops
        .update(&made.id, row_op("Triage now", "Triage {row.title}"))
        .await
        .unwrap();
    assert_eq!(changed.label, "Triage now");
    assert!(
        fx.published()
            .iter()
            .filter(|e| matches!(e.kind, EventKind::PromptOperationsUpdated {}))
            .count()
            >= 2
    );
    ops.delete(&made.id).await.unwrap();
    assert!(matches!(
        ops.get(&made.id).await,
        Err(OperationError::NotFound)
    ));
}

#[tokio::test]
async fn a_person_s_own_come_before_a_plugin_s() {
    // The fixture's `tickets` manifest ships `tickets:summarize` and `tickets:sweep_all`.
    let fx = ops_fixture().await;
    fx.operations()
        .create(row_op("b", "{row.title}"))
        .await
        .unwrap();
    fx.operations()
        .create(row_op("A", "{row.title}"))
        .await
        .unwrap();
    let labels: Vec<String> = fx
        .operations()
        .list()
        .await
        .unwrap()
        .into_iter()
        .map(|o| o.label)
        .collect();
    assert_eq!(labels, ["A", "b", "Summarize tickets", "Sweep all tickets"]);
}

#[tokio::test]
async fn a_plugin_s_operation_cannot_be_changed_or_deleted() {
    let fx = ops_fixture().await;
    assert!(matches!(
        fx.operations()
            .update("tickets:summarize", row_op("x", "{row.title}"))
            .await,
        Err(OperationError::NotEditable)
    ));
    assert!(matches!(
        fx.operations().delete("tickets:summarize").await,
        Err(OperationError::NotEditable)
    ));
}

#[tokio::test]
async fn every_rule_of_a_person_s_operation_has_its_sentence() {
    let fx = ops_fixture().await;
    let cases: Vec<(NewPromptOperation, &str)> = vec![
        (
            NewPromptOperation {
                label: String::new(),
                ..row_op("x", "{row.title}")
            },
            "the label must be 1 to 128 characters with no hidden characters",
        ),
        (
            row_op("x", "{row.nope}"),
            "the prompt names {row.nope}, which is not a built-in member or a field of what the operation applies to",
        ),
        (
            dataset_op("x", "{row.title}"),
            "the prompt names {row.title}, but an operation on more than one record is given no record's fields: use {count}",
        ),
        (
            NewPromptOperation {
                model: Some("opus".into()),
                ..row_op("x", "{row.title}")
            },
            "a model or a thinking level needs a program",
        ),
        (
            NewPromptOperation {
                program: Some(AgentProgram::ClaudeCode),
                model: Some("-x".into()),
                ..row_op("x", "{row.title}")
            },
            INVALID_MODEL,
        ),
        (
            NewPromptOperation {
                repository: Some(RepoId::new()),
                ..row_op("x", "{row.title}")
            },
            "no such repository",
        ),
        (
            NewPromptOperation {
                record_cap: CapSetting::Limit(0),
                ..row_op("x", "{row.title}")
            },
            "a record cap is 1 to 100000",
        ),
        (
            with_target(
                row_op("x", "{row.title}"),
                OperationTarget::Shape {
                    shape: "widget".into(),
                },
            ),
            "no such shape",
        ),
        (
            with_target(
                row_op("x", "{row.title}"),
                OperationTarget::Resource {
                    plugin_id: "tickets".into(),
                    resource: "nope".into(),
                },
            ),
            "no such resource",
        ),
    ];
    for (new, says) in cases {
        match fx.operations().create(new).await {
            Err(OperationError::Invalid(sentence)) => assert_eq!(sentence, says),
            other => panic!("{says}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn the_two_hundred_and_first_is_refused() {
    let fx = ops_fixture().await;
    for i in 0..200 {
        fx.operations()
            .create(row_op(&format!("op {i}"), "{row.title}"))
            .await
            .unwrap();
    }
    assert!(matches!(
        fx.operations()
            .create(row_op("one more", "{row.title}"))
            .await,
        Err(OperationError::TooMany)
    ));
}

#[tokio::test]
async fn an_operation_a_monitor_runs_cannot_be_deleted_or_retargeted() {
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    fx.state
        .store
        .set_follow_up(
            "m1",
            &OnAlert {
                operation_id: op.id.clone(),
                run_cap: CapSetting::Default,
            },
            Utc::now(),
        )
        .await
        .unwrap();
    assert!(matches!(
        fx.operations().delete(&op.id).await,
        Err(OperationError::InUse)
    ));
    assert!(matches!(
        fx.operations()
            .update(&op.id, dataset_op("Triage", "{count}"))
            .await,
        Err(OperationError::InUse)
    ));
    // A change that keeps `applies_to` is taken.
    fx.operations()
        .update(&op.id, row_op("Triage again", "{row.title}"))
        .await
        .unwrap();
}

#[tokio::test]
async fn an_unreadable_operation_is_left_out_never_written_over_and_may_be_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("smithagents.db");
    let store = Store::open(&db).await.unwrap();
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap();
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO prompt_operations (id, spec_json, created_at, updated_at) \
         VALUES ('bad', '{\"label\": 7}', ?, ?)",
    )
    .bind(&now)
    .bind(&now)
    .execute(&raw)
    .await
    .unwrap();
    let fx = ops_fixture_on(store).await;
    let ops = fx.operations();
    // Left out of the list, and a read of it answers the fixed sentence.
    let labels: Vec<String> = ops
        .list()
        .await
        .unwrap()
        .into_iter()
        .map(|o| o.label)
        .collect();
    assert_eq!(labels, ["Summarize tickets", "Sweep all tickets"]);
    for result in [
        ops.get("bad").await.map(|_| ()),
        ops.update("bad", row_op("x", "{row.title}"))
            .await
            .map(|_| ()),
    ] {
        match result {
            Err(e @ OperationError::Store(_)) => {
                assert_eq!(e.code(), "internal");
                assert_eq!(
                    e.message(),
                    "a stored prompt-based operation cannot be read"
                );
            }
            other => panic!("an unreadable operation was read or written: {other:?}"),
        }
    }
    let spec: String =
        sqlx::query_scalar("SELECT spec_json FROM prompt_operations WHERE id = 'bad'")
            .fetch_one(&raw)
            .await
            .unwrap();
    assert_eq!(spec, "{\"label\": 7}");
    // It still counts toward the 200, and may be deleted.
    ops.delete("bad").await.unwrap();
    assert!(matches!(
        ops.get("bad").await,
        Err(OperationError::NotFound)
    ));
}

#[tokio::test]
async fn the_fixture_with_programs_keeps_holds() {
    let fx = ops_fixture_with_programs().await;
    assert!(fx.state.programs.is_some());
}
