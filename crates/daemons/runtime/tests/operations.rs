//! A person's prompt-based operations and a plugin's, listed, made, changed,
//! deleted and checked, through the operation service over a real plugin
//! manager (`common/operations.rs`).

mod common;
#[path = "common/operations.rs"]
mod operations_support;

use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use chrono::Utc;
use helmsmith_protocol::agent::{
    Agent, AgentProgram, AgentState, Effort, Isolation, CONTAINER_CLONE_TIMEOUT, INVALID_MODEL,
};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, AlertId, IntentId, OperationCallId, RepoId};
use helmsmith_protocol::intent::{AgentDefaults, Phase};
use helmsmith_protocol::monitor::{MonitorKind, MonitorTarget, NewMonitor};
use helmsmith_protocol::palette::palette;
use helmsmith_protocol::program::HoldReason;
use helmsmith_protocol::prompt_operation::{
    CallStarter, CallState, CallTarget, CapSetting, NewPromptOperation, OnAlert, OperationCall,
    OperationCallRequest, OperationCallsQuery, OperationOutcome, OperationTarget,
    PromptOperationOrigin,
};
use helmsmith_runtime::agents::rows::agents::AgentRows;
use helmsmith_runtime::intents::PolishRunner;
use helmsmith_runtime::monitors::rows::monitors::AlertsQuery;
use helmsmith_runtime::operations::rows::operations::OperationRows;
use helmsmith_runtime::operations::{
    gather, record_line, remove_call_dir, sweep_call_dirs, write_records, CallAnswer, Gather,
    OperationError, RecordsFile, STOPPED_BEFORE_INTENT, STOPPED_BEFORE_START,
};
use helmsmith_runtime::paths::Paths;
use helmsmith_runtime::plugins::rows::plugins::PluginRows;
use helmsmith_runtime::store::{Store, StoreError};
use operations_support::{
    big_dataset_op, big_view, dataset_op, dir_is_empty, ids, ops_fixture, ops_fixture_on,
    ops_fixture_with_big_items, ops_fixture_with_containers, ops_fixture_with_env,
    ops_fixture_with_programs, ops_fixture_without_repos, records_call, records_preview,
    records_target, row_op, selection_op, shape_dataset_op, shape_row_op, view_call,
    wait_for_requests, wait_until, REFUSED_ENV, WAIT,
};
use serde_json::json;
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
    let monitor = fx.each_monitor_on_open_tickets().await;
    fx.state
        .store
        .set_follow_up(
            &monitor,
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

// A plugin's monitor its manifest no longer declares holds its operation no more: the monitors'
// purge takes its follow-up.
#[tokio::test]
async fn a_monitor_no_longer_declared_holds_its_operation_no_more() {
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    let on = OnAlert {
        operation_id: op.id.clone(),
        run_cap: CapSetting::Default,
    };
    fx.state
        .store
        .set_follow_up("gone-plugin:many", &on, Utc::now())
        .await
        .unwrap();
    fx.operations()
        .update(&op.id, dataset_op("Triage", "{count}"))
        .await
        .unwrap_or_else(|e| panic!("the change was refused: {e}"));
    fx.operations()
        .delete(&op.id)
        .await
        .unwrap_or_else(|e| panic!("the delete was refused: {e}"));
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
    assert_eq!(fx.state.store.user_operation_count().await.unwrap(), 1);
    ops.delete("bad").await.unwrap();
    assert_eq!(fx.state.store.user_operation_count().await.unwrap(), 0);
    assert!(matches!(
        ops.get("bad").await,
        Err(OperationError::NotFound)
    ));
}

#[tokio::test]
async fn a_row_call_takes_one_stored_record() {
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    let got = fx
        .gather(&op, records_target(&["T3"]), Some(2000))
        .await
        .unwrap();
    assert_eq!(ids(&got), ["T3"]);
    assert!(matches!(
        fx.gather(&op, records_target(&["T3", "T4"]), Some(2000)).await,
        Err(OperationError::InvalidCall(s)) if s == "this operation takes one record"
    ));
    assert!(matches!(
        fx.gather(&op, records_target(&["nope"]), Some(2000)).await,
        Err(OperationError::RecordNotFound)
    ));
}

#[tokio::test]
async fn a_selection_keeps_its_order_and_counts_what_is_gone() {
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(selection_op("Sort", "{count}"))
        .await
        .unwrap();
    let got = fx
        .gather(&op, records_target(&["T4", "gone", "T1"]), Some(2000))
        .await
        .unwrap();
    assert_eq!((ids(&got), got.missing), (vec!["T4", "T1"], 1));
    // The cap cuts a selection too: what it did not read is counted.
    let capped = fx
        .gather(&op, records_target(&["T4", "gone", "T1", "T2"]), Some(2))
        .await
        .unwrap();
    assert_eq!(
        (ids(&capped), capped.missing, capped.past_cap),
        (vec!["T4", "T1"], 1, 1)
    );
}

#[tokio::test]
async fn a_selection_gives_a_repeated_id_once_in_its_first_place() {
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(selection_op("Sort", "{count}"))
        .await
        .unwrap();
    let got = fx
        .gather(
            &op,
            records_target(&["T4", "T1", "T4", "gone", "gone", "T1"]),
            Some(2000),
        )
        .await
        .unwrap();
    assert_eq!(
        (ids(&got), got.missing, got.past_cap),
        (vec!["T4", "T1"], 1, 0)
    );
    // A repeat past the cap is not counted past it a second time.
    let capped = fx
        .gather(&op, records_target(&["T4", "T1", "T2", "T4"]), Some(2))
        .await
        .unwrap();
    assert_eq!((ids(&capped), capped.past_cap), (vec!["T4", "T1"], 1));
}

#[tokio::test]
async fn a_selection_stopped_by_size_splits_what_it_leaves_out() {
    // 60 tickets of 1 MiB each, selected with a cap of 55: the reading stops
    // before the cap, so what it did not read up to the cap is left out for
    // its size and the rest for the cap.
    let fx = ops_fixture_with_big_items(60).await;
    let op = fx
        .operations()
        .create(selection_op("Read", "{count}"))
        .await
        .unwrap();
    let all: Vec<String> = (0..60).map(|n| format!("B{n:02}")).collect();
    let all: Vec<&str> = all.iter().map(String::as_str).collect();
    let got = fx
        .gather(&op, records_target(&all), Some(55))
        .await
        .unwrap();
    let handed = u64::try_from(got.records.len()).unwrap();
    assert!(handed < 55, "{handed}");
    assert_eq!(
        (got.past_size, got.past_cap, got.missing),
        (55 - handed, 5, 0)
    );
}

#[tokio::test]
async fn a_view_s_records_come_in_its_order_up_to_the_cap() {
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(dataset_op("Sweep", "{count}"))
        .await
        .unwrap();
    let open = CallTarget::View {
        plugin_id: "tickets".into(),
        resource: "ticket".into(),
        q: None,
        sort: Some("updated_at:desc".into()),
        filter: Some(json!({"state": ["open"]})),
        parent: None,
    };
    let got = fx.gather(&op, open.clone(), Some(2)).await.unwrap();
    assert_eq!((ids(&got), got.past_cap), (vec!["T5", "T3"], 1));
    let all = fx.gather(&op, open, None).await.unwrap();
    assert_eq!((ids(&all), all.past_cap), (vec!["T5", "T3", "T1"], 0));
}

#[tokio::test]
async fn a_shape_view_merges_every_resource_of_the_shape() {
    // The fixture's second plugin, `desk`, has a `case` resource of shape `ticket`
    // with two cases.
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(shape_dataset_op("Sweep all", "{count}"))
        .await
        .unwrap();
    let got = fx
        .gather(
            &op,
            CallTarget::ShapeView {
                shape: "ticket".into(),
                filter: None,
                sort: Some("title".into()),
            },
            Some(4),
        )
        .await
        .unwrap();
    assert_eq!(got.records.len(), 4);
    assert_eq!(got.past_cap, 3);
    assert_eq!(got.sources.len(), 2);
    // By title, ignoring case, over both resources.
    assert_eq!(ids(&got), ["C1", "C2", "T5", "T1"]);
}

#[tokio::test]
async fn reading_stops_at_50_mib() {
    // A fixture plugin whose 60 items each hold a 1 MiB `body`.
    let fx = ops_fixture_with_big_items(60).await;
    let op = fx.operations().create(big_dataset_op()).await.unwrap();
    let got = fx.gather(&op, big_view(), None).await.unwrap();
    let bytes: usize = got
        .records
        .iter()
        .map(|(s, item)| {
            serde_json::to_vec(&record_line(&got.sources[*s], item))
                .unwrap()
                .len()
                + 1
        })
        .sum();
    assert!(bytes <= 50 * 1024 * 1024);
    assert!(bytes > 49 * 1024 * 1024, "stopped early: {bytes} bytes");
    assert_eq!(got.records.len() as u64 + got.past_size, 60);
    // No cap: nothing is left out for one.
    assert_eq!(got.past_cap, 0);
}

#[tokio::test]
async fn a_shape_view_stops_at_the_first_record_past_50_mib() {
    // The big tickets, newest first, then a small case older than all of them:
    // the reading stops at the first ticket that does not fit, so the case,
    // which comes after it, is not given either.
    let fx = ops_fixture_with_big_items(60).await;
    fx.seed_old_case("C9").await;
    let op = fx
        .operations()
        .create(shape_dataset_op("Sweep all", "{count}"))
        .await
        .unwrap();
    let newest_first = CallTarget::ShapeView {
        shape: "ticket".into(),
        filter: None,
        sort: Some("updated_at:desc".into()),
    };
    let got = fx.gather(&op, newest_first, None).await.unwrap();
    let given = ids(&got);
    assert!(
        given.len() < 60 && given.iter().all(|id| id.starts_with('B')),
        "{given:?}"
    );
    assert_eq!(got.records.len() as u64 + got.past_size, 61);
    assert_eq!(got.past_cap, 0);
}

#[tokio::test]
async fn a_shape_view_by_time_puts_a_record_with_none_last_either_way() {
    // The cases C1 and C2, a case with no time, and the tickets T1 to T5:
    // the store lists a record with no time last whichever the way, and the
    // merge orders them the same.
    let fx = ops_fixture().await;
    fx.seed_case_without_time("C0").await;
    let stored = fx.state.store.get_item("desk", "case", "C0").await.unwrap();
    assert!(stored.is_some_and(|c| c.updated_at.is_none()));
    let op = fx
        .operations()
        .create(shape_dataset_op("Sweep all", "{count}"))
        .await
        .unwrap();
    let by_time = |sort: &str| CallTarget::ShapeView {
        shape: "ticket".into(),
        filter: None,
        sort: Some(sort.into()),
    };
    let oldest_first = fx
        .gather(&op, by_time("updated_at"), Some(4))
        .await
        .unwrap();
    assert_eq!(
        (ids(&oldest_first), oldest_first.past_cap),
        (vec!["C1", "T1", "C2", "T2"], 4)
    );
    let every = fx.gather(&op, by_time("updated_at"), None).await.unwrap();
    assert_eq!(
        ids(&every),
        ["C1", "T1", "C2", "T2", "T3", "T4", "T5", "C0"]
    );
    let newest_first = fx
        .gather(&op, by_time("updated_at:desc"), None)
        .await
        .unwrap();
    assert_eq!(
        ids(&newest_first),
        ["T5", "T4", "T3", "C2", "T2", "C1", "T1", "C0"]
    );
}

#[tokio::test]
async fn a_resource_operation_takes_a_shape_view_whose_records_are_all_its_own() {
    let fx = ops_fixture().await;
    let dataset = fx
        .operations()
        .create(dataset_op("D", "{count}"))
        .await
        .unwrap();
    // Only tickets changed after 3 December: no case matches.
    let recent = CallTarget::ShapeView {
        shape: "ticket".into(),
        filter: Some(json!({"updated_at": {"after": "2026-12-03T00:00:00Z"}})),
        sort: Some("updated_at:desc".into()),
    };
    let got = match fx.gather(&dataset, recent, None).await {
        Ok(got) => got,
        Err(e) => panic!("a view of tickets only was refused: {e:?}"),
    };
    assert_eq!(ids(&got), ["T5", "T4", "T3"]);
    // The cases, which the operation does not take, are no source of it.
    assert_eq!(got.sources.len(), 1);
    assert_eq!(got.sources[0].decl.kind, "ticket");
    // Every record that matches counts, not only those the cap lets through:
    // the first two are tickets, but cases match further down.
    let newest_first = CallTarget::ShapeView {
        shape: "ticket".into(),
        filter: None,
        sort: Some("updated_at:desc".into()),
    };
    assert!(matches!(
        fx.gather(&dataset, newest_first, Some(2)).await,
        Err(OperationError::InvalidCall(s)) if s == "this operation does not apply to these records"
    ));
}

#[tokio::test]
async fn the_target_must_fit_the_scope_and_the_operation() {
    let fx = ops_fixture().await;
    let row = fx
        .operations()
        .create(row_op("R", "{row.title}"))
        .await
        .unwrap();
    let selection = fx
        .operations()
        .create(selection_op("S", "{count}"))
        .await
        .unwrap();
    let dataset = fx
        .operations()
        .create(dataset_op("D", "{count}"))
        .await
        .unwrap();
    let view = big_view();
    let refused = |result: Result<_, OperationError>| match result {
        Err(OperationError::InvalidCall(sentence)) => sentence,
        Err(other) => panic!("a different refusal: {other:?}"),
        Ok(_) => panic!("the call was taken"),
    };
    assert_eq!(
        refused(fx.gather(&row, view.clone(), None).await),
        "this operation takes one record"
    );
    assert_eq!(
        refused(fx.gather(&selection, view.clone(), None).await),
        "this operation takes selected records"
    );
    assert_eq!(
        refused(fx.gather(&dataset, records_target(&["T1"]), None).await),
        "this operation takes the records of a view"
    );
    // A selection holds 1 to 10,000 ids, each of 1 to 4,096 bytes.
    let many: Vec<String> = (0..=10_000).map(|n| format!("T{n}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let long = "x".repeat(4097);
    for ids in [vec![], many, vec!["T1", ""], vec![long.as_str()]] {
        assert_eq!(
            refused(fx.gather(&selection, records_target(&ids), None).await),
            "a selection is 1 to 10000 record ids"
        );
    }
    // Records of a resource the operation does not take.
    let cases = CallTarget::Records {
        plugin_id: "desk".into(),
        resource: "case".into(),
        ids: vec!["C1".into()],
    };
    assert_eq!(
        refused(fx.gather(&row, cases, None).await),
        "this operation does not apply to these records"
    );
    // A view over the shape holds cases too, which an operation on tickets
    // does not take.
    let shaped = CallTarget::ShapeView {
        shape: "ticket".into(),
        filter: None,
        sort: None,
    };
    assert_eq!(
        refused(fx.gather(&dataset, shaped, None).await),
        "this operation does not apply to these records"
    );
}

#[tokio::test]
async fn a_view_its_resource_does_not_allow_is_refused() {
    let fx = ops_fixture().await;
    let dataset = fx
        .operations()
        .create(dataset_op("D", "{count}"))
        .await
        .unwrap();
    let shaped = fx
        .operations()
        .create(shape_dataset_op("S", "{count}"))
        .await
        .unwrap();
    let view = |sort: Option<&str>, filter: Option<serde_json::Value>, parent: Option<&str>| {
        CallTarget::View {
            plugin_id: "tickets".into(),
            resource: "ticket".into(),
            q: None,
            sort: sort.map(Into::into),
            filter,
            parent: parent.map(Into::into),
        }
    };
    let shape_view =
        |sort: Option<&str>, filter: Option<serde_json::Value>| CallTarget::ShapeView {
            shape: "ticket".into(),
            filter,
            sort: sort.map(Into::into),
        };
    let cases = [
        // `body` is not sortable; `up` is not a way; no field is `nope`; a
        // ticket has no parent field.
        (&dataset, view(Some("body"), None, None)),
        (&dataset, view(Some("title:up"), None, None)),
        (&dataset, view(None, Some(json!({"nope": ["x"]})), None)),
        (&dataset, view(None, None, Some("T1"))),
        // A shape view sorts by `title` or `updated_at` only; no role is `nope`.
        (&shaped, shape_view(Some("reference"), None)),
        (&shaped, shape_view(None, Some(json!({"nope": ["x"]})))),
    ];
    // Every case is asked, and each one not refused so is named.
    let mut not_refused = Vec::new();
    for (op, target) in cases {
        match fx.gather(op, target.clone(), None).await {
            Err(OperationError::InvalidCall(sentence))
                if sentence
                    == "the view's sort, filter or parent is not valid for this resource" => {}
            other => not_refused.push(format!("{target:?}: {other:?}")),
        }
    }
    assert!(not_refused.is_empty(), "{not_refused:#?}");
}

fn monitor_of(kind: MonitorKind, target: MonitorTarget) -> NewMonitor {
    let each = kind == MonitorKind::Each;
    NewMonitor {
        label: "Open".into(),
        target,
        filter: json!({"state": ["open"]}),
        kind,
        level: each.then_some(helmsmith_protocol::monitor::AlertLevel::Warn),
        warn_at: (!each).then_some(1),
        alert_at: None,
        compare: None,
        hold_secs: None,
        renotify_secs: None,
        message: None,
    }
}

async fn alerts_of(
    fx: &operations_support::OpsFx,
    monitor_id: &str,
) -> Vec<helmsmith_protocol::monitor::Alert> {
    let Some(monitors) = fx.state.monitors.as_ref() else {
        panic!("the fixture has no monitor service");
    };
    monitors
        .alerts(&AlertsQuery {
            state: None,
            monitor: Some(monitor_id),
            monitors: None,
            before: None,
            limit: 500,
        })
        .await
        .unwrap_or_else(|e| panic!("the alerts were not read: {e}"))
}

#[tokio::test]
async fn an_alert_s_call_takes_the_record_that_alerted_or_the_matching_records() {
    let fx = ops_fixture().await;
    let monitors = fx.state.monitors.as_ref().unwrap();
    let tickets = MonitorTarget::Resource {
        plugin_id: "tickets".into(),
        resource: "ticket".into(),
    };
    // An `each` monitor: one alert per open ticket.
    let each = monitors
        .create(monitor_of(MonitorKind::Each, tickets.clone()))
        .await
        .unwrap();
    let alerts = alerts_of(&fx, &each.id).await;
    let alert = alerts
        .iter()
        .find(|a| a.record.as_ref().is_some_and(|r| r.id == "T3"))
        .expect("an alert on T3");
    let row = fx
        .operations()
        .create(row_op("R", "{row.title}"))
        .await
        .unwrap();
    let got = fx
        .gather(&row, CallTarget::Alert { alert_id: alert.id }, None)
        .await
        .unwrap();
    assert_eq!(ids(&got), ["T3"]);
    let context = got.alert.expect("the alert's context");
    assert_eq!(context.monitor_label, "Open");
    assert_eq!(context.message, alert.message);
    // A dataset operation does not take an `each` alert.
    let dataset = fx
        .operations()
        .create(dataset_op("D", "{count}"))
        .await
        .unwrap();
    assert!(matches!(
        fx.gather(&dataset, CallTarget::Alert { alert_id: alert.id }, None).await,
        Err(OperationError::InvalidCall(s)) if s == "this operation takes the records of a view"
    ));
    // A `count` monitor's alert: the matching records, newest first.
    let count = monitors
        .create(monitor_of(MonitorKind::Count, tickets))
        .await
        .unwrap();
    let counted = alerts_of(&fx, &count.id).await;
    let alert = counted.first().expect("the count monitor's alert");
    let got = fx
        .gather(&dataset, CallTarget::Alert { alert_id: alert.id }, Some(2))
        .await
        .unwrap();
    assert_eq!((ids(&got), got.past_cap), (vec!["T5", "T3"], 1));
    assert!(got.alert.is_some());
    assert!(matches!(
        fx.gather(&row, CallTarget::Alert { alert_id: alert.id }, None).await,
        Err(OperationError::InvalidCall(s)) if s == "this operation takes one record"
    ));
    // An alert that is not stored.
    assert!(matches!(
        fx.gather(
            &row,
            CallTarget::Alert {
                alert_id: helmsmith_protocol::ids::AlertId::new()
            },
            None
        )
        .await,
        Err(OperationError::AlertNotFound)
    ));
}

#[tokio::test]
async fn an_alert_of_what_the_operation_does_not_take_is_refused() {
    let fx = ops_fixture().await;
    let monitors = fx.state.monitors.as_ref().unwrap();
    let cases = monitors
        .create(monitor_of(
            MonitorKind::Each,
            MonitorTarget::Resource {
                plugin_id: "desk".into(),
                resource: "case".into(),
            },
        ))
        .await
        .unwrap();
    let alerts = alerts_of(&fx, &cases.id).await;
    let alert = alerts.first().expect("an alert on a case");
    // A row operation on tickets does not apply to a monitor of cases.
    let row = fx
        .operations()
        .create(row_op("R", "{row.title}"))
        .await
        .unwrap();
    assert!(matches!(
        fx.gather(&row, CallTarget::Alert { alert_id: alert.id }, None).await,
        Err(OperationError::InvalidCall(s))
            if s == "this operation does not apply to what this alert's monitor watches"
    ));
    // A `count` monitor of cases, and one over the shape: a dataset operation on
    // tickets takes neither; the shape's own operation takes the second, over
    // both resources, newest first.
    let case_count = monitors
        .create(monitor_of(
            MonitorKind::Count,
            MonitorTarget::Resource {
                plugin_id: "desk".into(),
                resource: "case".into(),
            },
        ))
        .await
        .unwrap();
    let shape_count = monitors
        .create(NewMonitor {
            filter: json!({}),
            ..monitor_of(
                MonitorKind::Count,
                MonitorTarget::Shape {
                    shape: "ticket".into(),
                },
            )
        })
        .await
        .unwrap();
    let dataset = fx
        .operations()
        .create(dataset_op("D", "{count}"))
        .await
        .unwrap();
    let mut counted = Vec::new();
    for monitor in [&case_count, &shape_count] {
        let alerts = alerts_of(&fx, &monitor.id).await;
        let alert_id = alerts.first().expect("a count monitor's alert").id;
        assert!(matches!(
            fx.gather(&dataset, CallTarget::Alert { alert_id }, None).await,
            Err(OperationError::InvalidCall(s))
                if s == "this operation does not apply to what this alert's monitor watches"
        ));
        counted.push(alert_id);
    }
    let shaped = fx
        .operations()
        .create(shape_dataset_op("S", "{count}"))
        .await
        .unwrap();
    let shape_alert = CallTarget::Alert {
        alert_id: counted[1],
    };
    let got = fx.gather(&shaped, shape_alert, None).await.unwrap();
    assert_eq!(ids(&got), ["T5", "T4", "T3", "C2", "T2", "C1", "T1"]);
}

/// The first alert of `monitor_id` on the record `id`.
async fn alert_on(fx: &operations_support::OpsFx, monitor_id: &str, id: &str) -> AlertId {
    let alerts = alerts_of(fx, monitor_id).await;
    let Some(alert) = alerts
        .iter()
        .find(|a| a.record.as_ref().is_some_and(|r| r.id == id))
    else {
        panic!("no alert on {id}");
    };
    alert.id
}

#[tokio::test]
async fn an_alert_with_no_monitor_service_is_no_such_alert() {
    let fx = ops_fixture().await;
    let monitors = fx.state.monitors.as_ref().unwrap();
    let tickets = MonitorTarget::Resource {
        plugin_id: "tickets".into(),
        resource: "ticket".into(),
    };
    let each = monitors
        .create(monitor_of(MonitorKind::Each, tickets))
        .await
        .unwrap();
    let alert_id = alert_on(&fx, &each.id, "T3").await;
    let row = fx
        .operations()
        .create(row_op("R", "{row.title}"))
        .await
        .unwrap();
    let g = Gather {
        store: &fx.state.store,
        plugins: &fx.state.plugins,
        monitors: None,
        now: Utc::now(),
    };
    let got = gather(&g, &row, &CallTarget::Alert { alert_id }, None).await;
    assert!(matches!(got, Err(OperationError::AlertNotFound)), "{got:?}");
}

#[tokio::test]
async fn an_each_alert_whose_record_is_gone_is_no_such_record() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("smithagents.db");
    let store = Store::open(&db).await.unwrap();
    // The records are in the plugins' cache, beside the database.
    let cache = Store::cache_db_path(&db);
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&cache))
        .await
        .unwrap();
    let fx = ops_fixture_on(store).await;
    let monitors = fx.state.monitors.as_ref().unwrap();
    let tickets = MonitorTarget::Resource {
        plugin_id: "tickets".into(),
        resource: "ticket".into(),
    };
    let each = monitors
        .create(monitor_of(MonitorKind::Each, tickets))
        .await
        .unwrap();
    let alert_id = alert_on(&fx, &each.id, "T3").await;
    sqlx::query(
        "DELETE FROM resource_items WHERE plugin_id = 'tickets' AND resource = 'ticket' \
         AND item_id = 'T3'",
    )
    .execute(&raw)
    .await
    .unwrap();
    let row = fx
        .operations()
        .create(row_op("R", "{row.title}"))
        .await
        .unwrap();
    let got = fx.gather(&row, CallTarget::Alert { alert_id }, None).await;
    assert!(
        matches!(got, Err(OperationError::RecordNotFound)),
        "{got:?}"
    );
}

#[tokio::test]
async fn an_each_alert_of_a_shape_monitor_is_taken_as_its_record_s_resource_allows() {
    // An `each` monitor over the shape: one alert per open ticket and case. A
    // row operation takes an alert's record when it applies to that record's
    // resource.
    let fx = ops_fixture().await;
    let monitors = fx.state.monitors.as_ref().unwrap();
    let shape = monitors
        .create(NewMonitor {
            filter: json!({"status": ["todo"]}),
            ..monitor_of(
                MonitorKind::Each,
                MonitorTarget::Shape {
                    shape: "ticket".into(),
                },
            )
        })
        .await
        .unwrap();
    let on_ticket = CallTarget::Alert {
        alert_id: alert_on(&fx, &shape.id, "T3").await,
    };
    let on_case = CallTarget::Alert {
        alert_id: alert_on(&fx, &shape.id, "C1").await,
    };
    let on_tickets = fx
        .operations()
        .create(row_op("R", "{row.title}"))
        .await
        .unwrap();
    let on_the_shape = fx
        .operations()
        .create(with_target(
            row_op("S", "{row.title}"),
            OperationTarget::Shape {
                shape: "ticket".into(),
            },
        ))
        .await
        .unwrap();
    let got = fx.gather(&on_tickets, on_ticket, None).await.unwrap();
    assert_eq!(ids(&got), ["T3"]);
    assert!(matches!(
        fx.gather(&on_tickets, on_case.clone(), None).await,
        Err(OperationError::InvalidCall(s))
            if s == "this operation does not apply to what this alert's monitor watches"
    ));
    let got = fx.gather(&on_the_shape, on_case, None).await;
    assert!(got.as_ref().is_ok_and(|g| ids(g) == ["C1"]), "{got:?}");
}

#[tokio::test]
async fn a_record_line_holds_the_record_and_its_address() {
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(row_op("R", "{row.title}"))
        .await
        .unwrap();
    let got = fx.gather(&op, records_target(&["T3"]), None).await.unwrap();
    let (s, item) = &got.records[0];
    let line = record_line(&got.sources[*s], item);
    assert_eq!(got.sources[*s].plugin_name, "Tickets");
    assert_eq!(line["plugin_id"], "tickets");
    assert_eq!(line["resource"], "ticket");
    assert_eq!(line["id"], "T3");
    assert_eq!(line["title"], "Third ticket");
    assert_eq!(line["updated_at"], "2026-12-03T10:00:00Z");
    assert_eq!(line["fields"]["reference"], "REF-3");
}

/// A person's call, in `state`, whose agent is `agent`.
fn person_call(state: CallState, agent: Option<AgentId>) -> OperationCall {
    let now = Utc::now();
    OperationCall {
        id: OperationCallId::new(),
        operation_id: "op".into(),
        label: "Triage".into(),
        started_by: CallStarter::Person,
        state,
        outcome: OperationOutcome::Chat,
        agent_id: agent,
        intent_id: None,
        records: Vec::new(),
        record_count: 0,
        left_out: 0,
        reason: None,
        created_at: now,
        updated_at: now,
    }
}

/// The permission bits of `path`.
fn mode(path: &Path) -> u32 {
    std::fs::metadata(path)
        .unwrap_or_else(|e| panic!("no metadata: {e}"))
        .permissions()
        .mode()
        & 0o777
}

#[tokio::test]
async fn the_records_folder_is_private_and_the_sweep_removes_finished_ones() {
    let fx = ops_fixture().await;
    let store = &fx.state.store;
    let paths = Paths {
        home: fx.tmp.path().join("home"),
    };
    let now = Utc::now();
    let closed = Agent {
        id: AgentId::new(),
        name: "agent".into(),
        color: palette()[0],
        repo_id: fx.repo.id,
        worktree_path: fx.tmp.path().join("worktree"),
        branch: Some("agent/one".into()),
        harness_session_id: None,
        state: AgentState::Stopped,
        created_at: now,
        closed_at: Some(now),
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        isolation: Isolation::Worktree,
        delivery: None,
        sandbox: None,
        model: None,
        effort: None,
        work_session_id: None,
        working_copies: Vec::new(),
        has_set: false,
        in_cli: None,
        role: None,
    };
    store.insert_agent(&closed).await.unwrap();
    // A call whose agent is closed is finished; one still starting is not.
    let finished = person_call(CallState::Started, Some(closed.id));
    let starting = person_call(CallState::Starting, None);
    for call in [&finished, &starting] {
        // A person's call: not automatic, as its starter says.
        assert!(store.insert_call(call, &[], false).await.unwrap());
    }
    let file = RecordsFile {
        records_jsonl: b"{\"id\":\"T1\"}\n".to_vec(),
        fields_json: b"[]".to_vec(),
    };
    let finished_dir = paths.operation_call_dir(finished.id);
    let starting_dir = paths.operation_call_dir(starting.id);
    let stray = paths.operation_call_dir(OperationCallId::new());
    for dir in [&finished_dir, &starting_dir, &stray] {
        write_records(dir, &file).unwrap();
    }
    assert!(finished_dir.is_dir(), "the records folder was not made");
    assert_eq!(mode(&paths.operations_dir()), 0o700);
    assert_eq!(mode(&finished_dir), 0o700);
    for (name, bytes) in [
        ("records.jsonl", &file.records_jsonl),
        ("fields.json", &file.fields_json),
    ] {
        assert_eq!(mode(&finished_dir.join(name)), 0o600, "{name}");
        assert_eq!(&std::fs::read(finished_dir.join(name)).unwrap(), bytes);
    }
    let not_an_id = paths.operations_dir().join("not-a-call");
    std::fs::create_dir(&not_an_id).unwrap();

    let swept = sweep_call_dirs(store, &paths).await.unwrap();
    assert_eq!((swept.removed, swept.failed.len()), (3, 0));
    assert!(!finished_dir.exists(), "a finished call's folder was kept");
    assert!(
        starting_dir.is_dir(),
        "a starting call's folder was removed"
    );
    assert!(!stray.exists(), "a folder naming no call was kept");
    assert!(
        !not_an_id.exists(),
        "a folder whose name is no call id was kept"
    );
    // A folder is removed whole, and one that is not there is no error.
    remove_call_dir(&starting_dir).unwrap();
    assert!(!starting_dir.exists());
    remove_call_dir(&starting_dir).unwrap();
}

/// Sets the permission bits of `path` to `mode`.
fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .unwrap_or_else(|e| panic!("the mode was not set: {e}"));
}

#[tokio::test]
async fn a_records_folder_that_cannot_be_removed_is_said_by_its_call() {
    let fx = ops_fixture().await;
    let store = &fx.state.store;
    let paths = Paths {
        home: fx.tmp.path().join("home"),
    };
    let finished = person_call(CallState::Failed, None);
    assert!(store.insert_call(&finished, &[], false).await.unwrap());
    let dir = paths.operation_call_dir(finished.id);
    let file = RecordsFile {
        records_jsonl: Vec::new(),
        fields_json: b"[]".to_vec(),
    };
    write_records(&dir, &file).unwrap();
    // A folder in it whose file this user may not remove.
    let locked = dir.join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::write(locked.join("file"), b"x").unwrap();
    set_mode(&locked, 0o500);
    let refused = remove_call_dir(&dir);
    let swept = sweep_call_dirs(store, &paths).await;
    set_mode(&locked, 0o700);
    assert_eq!(
        refused.map_err(|e| e.kind()),
        Err(ErrorKind::PermissionDenied)
    );
    let swept = swept.unwrap();
    assert_eq!(swept.removed, 0);
    assert_eq!(
        swept.failed,
        [(Some(finished.id), ErrorKind::PermissionDenied)]
    );
    // Once it can be, it is; a folder that is gone is no error.
    remove_call_dir(&dir).unwrap();
    assert!(!dir.exists());
    remove_call_dir(&dir).unwrap();
    // The operations folder cannot be listed: said with no call.
    let all = paths.operations_dir();
    set_mode(&all, 0o300);
    let swept = sweep_call_dirs(store, &paths).await;
    set_mode(&all, 0o700);
    assert_eq!(swept.unwrap().failed, [(None, ErrorKind::PermissionDenied)]);
}

#[tokio::test]
async fn the_records_folder_is_never_reached_through_a_link() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths {
        home: tmp.path().join("home"),
    };
    let elsewhere = tmp.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let file = RecordsFile {
        records_jsonl: b"{}\n".to_vec(),
        fields_json: b"[]".to_vec(),
    };
    // A link at the call's folder.
    std::fs::create_dir_all(paths.operations_dir()).unwrap();
    let id = OperationCallId::new();
    std::os::unix::fs::symlink(&elsewhere, paths.operation_call_dir(id)).unwrap();
    assert!(write_records(&paths.operation_call_dir(id), &file).is_err());
    // A link at the operations folder.
    std::fs::remove_dir_all(paths.operations_dir()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, paths.operations_dir()).unwrap();
    let id = OperationCallId::new();
    assert!(write_records(&paths.operation_call_dir(id), &file).is_err());
    assert_eq!(
        std::fs::read_dir(&elsewhere).unwrap().count(),
        0,
        "something was written through a link"
    );
}

#[tokio::test]
async fn nothing_is_removed_through_a_link_at_the_operations_folder() {
    let fx = ops_fixture().await;
    let store = &fx.state.store;
    let paths = Paths {
        home: fx.tmp.path().join("home"),
    };
    let finished = person_call(CallState::Failed, None);
    assert!(store.insert_call(&finished, &[], false).await.unwrap());
    // A folder of the test's own, holding one that names no call and one named as the
    // finished call's, and a link to it at the operations folder.
    let elsewhere = fx.tmp.path().join("elsewhere");
    let keep = elsewhere.join("keep");
    let named = elsewhere.join(finished.id.to_string());
    for dir in [&keep, &named] {
        std::fs::create_dir_all(dir).unwrap();
    }
    assert!(!paths.operations_dir().exists(), "no call made it yet");
    std::os::unix::fs::symlink(&elsewhere, paths.operations_dir()).unwrap();

    let swept = sweep_call_dirs(store, &paths).await.unwrap();
    let refused = remove_call_dir(&paths.operation_call_dir(finished.id));
    assert!(keep.is_dir(), "a folder was removed through the link");
    assert!(
        named.is_dir(),
        "a call's folder was removed through the link"
    );
    assert_eq!(swept.removed, 0);
    // Said once, with no call; a call's own removal is refused the same way.
    assert_eq!(swept.failed, [(None, ErrorKind::NotADirectory)]);
    assert_eq!(refused.map_err(|e| e.kind()), Err(ErrorKind::NotADirectory));
    // A file there is no folder either; nothing there is no error.
    std::fs::remove_file(paths.operations_dir()).unwrap();
    std::fs::write(paths.operations_dir(), b"x").unwrap();
    let swept = sweep_call_dirs(store, &paths).await.unwrap();
    assert_eq!(swept.failed, [(None, ErrorKind::NotADirectory)]);
    std::fs::remove_file(paths.operations_dir()).unwrap();
    let swept = sweep_call_dirs(store, &paths).await.unwrap();
    assert_eq!((swept.removed, swept.failed.len()), (0, 0));
    remove_call_dir(&paths.operation_call_dir(finished.id)).unwrap();
}

#[tokio::test]
async fn the_sweep_keeps_the_folder_of_a_call_it_cannot_read_that_is_not_finished() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("smithagents.db");
    let store = Store::open(&db).await.unwrap();
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap();
    // A call still starting, written with an outcome this build does not know.
    let id = OperationCallId::new();
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO operation_calls (id, operation_id, label, started_by, automatic, state, \
         outcome, record_count, left_out, created_at, updated_at) \
         VALUES (?, 'op', 'Triage', 'person', 0, 'starting', 'sing', 0, 0, ?, ?)",
    )
    .bind(id.to_string())
    .bind(&now)
    .bind(&now)
    .execute(&raw)
    .await
    .unwrap();
    let fx = ops_fixture_on(store).await;
    let store = &fx.state.store;
    assert!(matches!(store.call(id).await, Err(StoreError::Corrupt(_))));
    let paths = Paths {
        home: fx.tmp.path().join("home"),
    };
    let folder = paths.operation_call_dir(id);
    let file = RecordsFile {
        records_jsonl: Vec::new(),
        fields_json: b"[]".to_vec(),
    };
    write_records(&folder, &file).unwrap();
    assert_eq!(sweep_call_dirs(store, &paths).await.unwrap().removed, 0);
    assert!(
        folder.is_dir(),
        "the folder of a call still starting was removed"
    );
}

#[tokio::test]
async fn a_call_on_one_record_starts_one_agent_with_the_message() {
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(row_op("Triage", "Triage {row.reference}: {row.title}"))
        .await
        .unwrap();
    let CallAnswer::Started(call) = fx
        .operations()
        .call(&op.id, records_call(&["T3"]))
        .await
        .unwrap()
    else {
        panic!("started")
    };
    assert_eq!(call.state, CallState::Started);
    let agent = fx
        .state
        .store
        .get_agent(call.agent_id.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent.repo_id, fx.repo.id);
    let sent = wait_for_requests(&fx.harness, 1).await;
    assert!(
        sent[0].prompt.starts_with("Triage REF-3: Third ticket"),
        "{}",
        sent[0].prompt
    );
    assert!(sent[0].prompt.contains("BEGIN RECORDS FROM Tickets"));
    assert!(fx.published().iter().any(|e| matches!(
        &e.kind,
        EventKind::OperationCallUpdated(c) if c.id == call.id && c.state == CallState::Started
    )));
    let kept = fx
        .state
        .store
        .calls(&OperationCallsQuery {
            agent: call.agent_id,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(kept[0].records[0].id, "T3");
    // A call on one record has its record in the message, never in a folder.
    let dir = fx.home().join("operations").join(call.id.to_string());
    assert!(!dir.exists());
}

#[tokio::test]
async fn an_agent_a_call_starts_gets_no_cli_until_its_first_turn_ends() {
    // Each turn of this fixture's harness waits 30 seconds: the first turn is in flight.
    let fx = operations_support::ops_fixture_with_follow_ups(3).await;
    let op = fx
        .operations()
        .create(row_op("Triage", "Triage {row.title}"))
        .await
        .unwrap();
    let CallAnswer::Started(call) = fx
        .operations()
        .call(&op.id, records_call(&["T1"]))
        .await
        .unwrap()
    else {
        panic!("started")
    };
    let agent = call.agent_id.unwrap();
    let agents = &fx.state.service;
    assert!(agents.turn_in_flight(agent), "its first turn runs");
    assert!(agents.cli_held_for_first_turn(agent));
    assert!(agents.stop_turn(agent).await.unwrap());
    let deadline = Instant::now() + Duration::from_secs(30);
    while agents.turn_in_flight(agent) {
        assert!(Instant::now() < deadline, "the turn never ended");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !agents.cli_held_for_first_turn(agent),
        "held after its first turn"
    );
}

/// A call on the `ticket` view in the fixture's repository: only `T3` of the
/// view names one, so the records do not choose it.
fn view_call_in(fx: &operations_support::OpsFx, preview: bool) -> OperationCallRequest {
    OperationCallRequest {
        repository: Some(fx.repo.id),
        ..view_call(preview)
    }
}

#[tokio::test]
async fn preview_starts_nothing() {
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(dataset_op("Sweep", "Sort {count} tickets."))
        .await
        .unwrap();
    let CallAnswer::Preview(p) = fx
        .operations()
        .call(&op.id, view_call_in(&fx, true))
        .await
        .unwrap()
    else {
        panic!("preview")
    };
    assert_eq!((p.records, p.left_out, p.records_in_file), (5, 0, true));
    assert!(p.message.starts_with("Sort 5 tickets."), "{}", p.message);
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
    assert!(fx
        .state
        .store
        .calls(&OperationCallsQuery::default())
        .await
        .unwrap()
        .is_empty());
    let folders = fx.home().join("operations");
    assert!(!folders.exists() || dir_is_empty(&folders));
}

#[tokio::test]
async fn a_dataset_call_hands_its_records_in_a_file_outside_the_worktree() {
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(dataset_op("Sweep", "Sort {count} tickets."))
        .await
        .unwrap();
    let CallAnswer::Started(call) = fx
        .operations()
        .call(&op.id, view_call_in(&fx, false))
        .await
        .unwrap()
    else {
        panic!("started")
    };
    let dir = fx.home().join("operations").join(call.id.to_string());
    assert_eq!(
        std::fs::read_to_string(dir.join("records.jsonl"))
            .unwrap()
            .lines()
            .count(),
        5
    );
    let agent = fx
        .state
        .store
        .get_agent(call.agent_id.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(!dir.starts_with(&agent.worktree_path));
    let sent = wait_for_requests(&fx.harness, 1).await;
    assert!(sent[0]
        .prompt
        .contains(&format!("{}/records.jsonl", dir.display())));
}

#[tokio::test]
async fn the_repository_is_the_call_s_then_the_operation_s_then_the_record_s_then_the_last_used() {
    // T3's `repository` is the identity of the fixture repository's made-up
    // `origin` (`fx.repo_identity()`); T1 names none.
    let fx = ops_fixture().await;
    assert!(!fx.repo_identity().is_empty());
    let other = fx.add_repo("other").await;
    let plain = fx
        .operations()
        .create(row_op("Plain", "{row.title}"))
        .await
        .unwrap();
    let own = fx
        .operations()
        .create(NewPromptOperation {
            repository: Some(other.id),
            ..row_op("Own", "{row.title}")
        })
        .await
        .unwrap();
    let repo_of = |a: CallAnswer| match a {
        CallAnswer::Preview(p) => p.repository,
        CallAnswer::Started(_) => panic!("a preview"),
    };
    let asked = OperationCallRequest {
        repository: Some(fx.repo.id),
        ..records_preview(&["T3"])
    };
    let ops = fx.operations();
    assert_eq!(repo_of(ops.call(&own.id, asked).await.unwrap()), fx.repo.id);
    assert_eq!(
        repo_of(ops.call(&own.id, records_preview(&["T3"])).await.unwrap()),
        other.id
    );
    assert_eq!(
        repo_of(ops.call(&plain.id, records_preview(&["T3"])).await.unwrap()),
        fx.repo.id
    );
    // The call's own repository that is not added is the agent service's
    // refusal.
    let missing = OperationCallRequest {
        repository: Some(RepoId::new()),
        ..records_preview(&["T3"])
    };
    assert_eq!(
        ops.call(&plain.id, missing).await.unwrap_err().code(),
        "repo_not_found"
    );
    fx.agent_in(other.id).await; // this daemon's newest agent works in `other`
    assert_eq!(
        repo_of(ops.call(&plain.id, records_preview(&["T1"])).await.unwrap()),
        other.id
    );
    // No route removes a repository today; a stored operation naming one not
    // added stands in.
    let stale = NewPromptOperation {
        repository: Some(RepoId::new()),
        ..row_op("Stale", "{row.title}")
    };
    fx.state
        .store
        .insert_user_operation("stale", &stale, Utc::now())
        .await
        .unwrap();
    assert_eq!(
        ops.call("stale", records_preview(&["T1"]))
            .await
            .unwrap_err()
            .code(),
        "operation_repository_gone"
    );
    let bare = ops_fixture_without_repos().await;
    let op = bare
        .operations()
        .create(row_op("Plain", "{row.title}"))
        .await
        .unwrap();
    assert_eq!(
        bare.operations()
            .call(&op.id, records_preview(&["T1"]))
            .await
            .unwrap_err()
            .code(),
        "no_repository"
    );
}

#[tokio::test]
async fn a_view_where_only_some_records_name_a_repository_runs_in_the_last_used_one() {
    // Only T3 of the view's five names a repository, the fixture's: one
    // record among many does not choose where the agent works.
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(dataset_op("Sweep", "Sort {count} tickets."))
        .await
        .unwrap();
    let ops = fx.operations();
    let answer = ops.call(&op.id, view_call(true)).await;
    assert!(
        matches!(&answer, Err(e) if e.code() == "no_repository"),
        "with none used before: {answer:?}"
    );
    let other = fx.add_repo("other").await;
    fx.agent_in(other.id).await; // this daemon's newest agent works in `other`
    let answer = ops.call(&op.id, view_call(true)).await;
    assert!(
        matches!(&answer, Ok(CallAnswer::Preview(p)) if p.repository == other.id),
        "the last used is {}: {answer:?}",
        other.id
    );
}

#[tokio::test]
async fn a_held_program_makes_nothing_and_says_why() {
    let fx = ops_fixture_with_programs().await;
    fx.programs()
        .set_hold(AgentProgram::ClaudeCode, HoldReason::Refused, None, None)
        .await
        .unwrap();
    let op = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    let e = fx
        .operations()
        .call(&op.id, records_call(&["T3"]))
        .await
        .unwrap_err();
    assert_eq!(e.code(), "program_held");
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
    assert!(fx
        .state
        .store
        .calls(&OperationCallsQuery::default())
        .await
        .unwrap()
        .is_empty());
}

/// What a call answers once `{row.assignee}` names nothing of the ticket.
const ASSIGNEE_GONE: &str = "the prompt names {row.assignee}, which is not a built-in member or a \
                             field of what the operation applies to";

#[tokio::test]
async fn a_placeholder_an_override_took_away_refuses_the_call() {
    let fx = ops_fixture().await;
    fx.assignee_override(true).await;
    let op = fx
        .operations()
        .create(row_op("Triage", "Triage {row.assignee}: {row.title}"))
        .await
        .unwrap();
    // Taken away after the operation was saved: the call checks it again.
    fx.assignee_override(false).await;
    for call in [records_preview(&["T3"]), records_call(&["T3"])] {
        let e = fx.operations().call(&op.id, call).await.unwrap_err();
        assert_eq!(
            (e.code(), e.message()),
            ("invalid_call", ASSIGNEE_GONE.to_owned())
        );
    }
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
    assert!(fx
        .state
        .store
        .calls(&OperationCallsQuery::default())
        .await
        .unwrap()
        .is_empty());
    assert!(fx.harness.requests().is_empty());
    // Given back, the same call runs.
    fx.assignee_override(true).await;
    assert!(matches!(
        fx.operations()
            .call(&op.id, records_call(&["T3"]))
            .await
            .unwrap(),
        CallAnswer::Started(_)
    ));
}

/// A call on `desk`'s case `C1`, in `repo` since a case names none.
fn case_call(repo: RepoId, preview: bool) -> OperationCallRequest {
    OperationCallRequest {
        target: CallTarget::Records {
            plugin_id: "desk".into(),
            resource: "case".into(),
            ids: vec!["C1".into()],
        },
        repository: Some(repo),
        preview,
    }
}

#[tokio::test]
async fn over_a_shape_a_role_the_record_s_resource_leaves_unfilled_reads_empty() {
    // The override gives the shape `ticket` the role `assignee` (the tickets' `body`); `desk`'s
    // cases, of that shape too, give it no field.
    let fx = ops_fixture().await;
    fx.assignee_override(true).await;
    let op = fx
        .operations()
        .create(shape_row_op("Triage", "Triage {row.assignee}: {row.title}"))
        .await
        .unwrap();
    let CallAnswer::Started(call) = fx
        .operations()
        .call(&op.id, case_call(fx.repo.id, false))
        .await
        .unwrap()
    else {
        panic!("started")
    };
    assert_eq!(call.state, CallState::Started);
    let sent = wait_for_requests(&fx.harness, 1).await;
    assert!(
        sent[0].prompt.starts_with("Triage : Case 1"),
        "{}",
        sent[0].prompt
    );
}

#[tokio::test]
async fn over_a_shape_a_placeholder_reads_its_role_never_a_field_of_that_key() {
    // The override gives the tickets' role `body` to a new `summary` field, which no ticket
    // fills; their own field keyed `body` ("Body of T3") keeps no role.
    let fx = ops_fixture().await;
    fx.summary_as_body_override().await;
    let over_shape = fx
        .operations()
        .create(shape_row_op("Plan", "Plan {row.body}."))
        .await
        .unwrap();
    let on_tickets = fx
        .operations()
        .create(row_op("Plan", "Plan {row.body}."))
        .await
        .unwrap();
    for (op, wanted) in [(&over_shape, "Plan ."), (&on_tickets, "Plan Body of T3.")] {
        let before = fx.harness.requests().len();
        assert!(matches!(
            fx.operations()
                .call(&op.id, records_call(&["T3"]))
                .await
                .unwrap(),
            CallAnswer::Started(_)
        ));
        let sent = wait_for_requests(&fx.harness, before + 1).await;
        let prompt = &sent[before].prompt;
        assert!(prompt.starts_with(wanted), "wanted {wanted:?}: {prompt}");
    }
}

#[tokio::test]
async fn over_a_shape_a_filled_role_reads_its_field_s_value() {
    let fx = ops_fixture().await;
    let mut got = Vec::new();
    // The tickets' role `body` on a new `summary` field, filled on T3; their own field keyed
    // `body` ("Body of T3") keeps no role.
    fx.summary_as_body_override().await;
    fx.set_ticket_field("T3", "summary", json!("Summary of T3"))
        .await;
    let plan = fx
        .operations()
        .create(shape_row_op("Plan", "Plan {row.body}."))
        .await
        .unwrap();
    got.push(("Plan Summary of T3.", sent_on_t3(&fx, &plan.id).await));
    // The tickets' `body` field given the role `assignee`.
    fx.assignee_override(true).await;
    let triage = fx
        .operations()
        .create(shape_row_op("Triage", "Triage {row.assignee}."))
        .await
        .unwrap();
    got.push(("Triage Body of T3.", sent_on_t3(&fx, &triage.id).await));
    assert!(
        got.iter()
            .all(|(wanted, prompt)| prompt.starts_with(wanted)),
        "{got:?}"
    );
}

/// The prompt a call of operation `id` on ticket `T3` sends.
async fn sent_on_t3(fx: &operations_support::OpsFx, id: &str) -> String {
    let before = fx.harness.requests().len();
    let answer = fx
        .operations()
        .call(id, records_call(&["T3"]))
        .await
        .unwrap_or_else(|e| panic!("the call was refused: {e}"));
    assert!(matches!(answer, CallAnswer::Started(_)));
    let sent = wait_for_requests(&fx.harness, before + 1).await;
    sent[before].prompt.clone()
}

#[tokio::test]
async fn over_a_shape_a_role_no_resource_of_it_gives_any_more_refuses_the_call() {
    let fx = ops_fixture().await;
    fx.assignee_override(true).await;
    let op = fx
        .operations()
        .create(shape_row_op("Triage", "Triage {row.assignee}: {row.title}"))
        .await
        .unwrap();
    // Taken away: no resource of the shape gives `assignee` a field now.
    fx.assignee_override(false).await;
    for preview in [true, false] {
        let e = fx
            .operations()
            .call(&op.id, case_call(fx.repo.id, preview))
            .await
            .unwrap_err();
        assert_eq!(
            (e.code(), e.message()),
            ("invalid_call", ASSIGNEE_GONE.to_owned())
        );
    }
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
    assert!(fx
        .state
        .store
        .calls(&OperationCallsQuery::default())
        .await
        .unwrap()
        .is_empty());
    assert!(fx.harness.requests().is_empty());
}

#[tokio::test]
async fn a_call_waits_for_its_program_s_start_gate() {
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap();
    let held = fx.state.service.hold_starts(AgentProgram::ClaudeCode).await;
    let ops = fx.operations();
    let id = op.id.clone();
    let call = tokio::spawn(async move { ops.call(&id, records_call(&["T3"])).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!call.is_finished());
    // Nothing is made under a closed gate.
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
    assert!(fx
        .state
        .store
        .calls(&OperationCallsQuery::default())
        .await
        .unwrap()
        .is_empty());
    drop(held);
    assert!(matches!(
        call.await.unwrap().unwrap(),
        CallAnswer::Started(_)
    ));
}

#[tokio::test]
async fn a_refused_sign_in_makes_nothing_and_says_why() {
    let fx = ops_fixture_with_env(Err(REFUSED_ENV.to_owned())).await;
    let op = fx
        .operations()
        .create(dataset_op("Sweep", "{count}"))
        .await
        .unwrap();
    let e = fx
        .operations()
        .call(&op.id, view_call_in(&fx, false))
        .await
        .unwrap_err();
    assert_eq!(e.code(), "agent_env_unresolved");
    assert_eq!(e.message(), REFUSED_ENV);
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
    assert!(fx
        .state
        .store
        .calls(&OperationCallsQuery::default())
        .await
        .unwrap()
        .is_empty());
    let folders = fx.home().join("operations");
    assert!(!folders.exists() || dir_is_empty(&folders));
}

#[tokio::test]
async fn an_operation_s_model_and_thinking_level_reach_each_turn() {
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(NewPromptOperation {
            program: Some(AgentProgram::ClaudeCode),
            model: Some("opus".into()),
            effort: Some(Effort::High),
            ..row_op("Triage", "{row.title}")
        })
        .await
        .unwrap();
    fx.operations()
        .call(&op.id, records_call(&["T3"]))
        .await
        .unwrap();
    let sent = wait_for_requests(&fx.harness, 1).await;
    assert_eq!(
        (sent[0].model.as_deref(), sent[0].effort),
        (Some("opus"), Some(Effort::High))
    );
}

#[tokio::test]
async fn a_closed_agent_s_records_folder_is_removed() {
    let fx = ops_fixture().await; // its housekeeping started
    let op = fx
        .operations()
        .create(dataset_op("Sweep", "{count}"))
        .await
        .unwrap();
    let CallAnswer::Started(call) = fx
        .operations()
        .call(&op.id, view_call_in(&fx, false))
        .await
        .unwrap()
    else {
        panic!("started")
    };
    let dir = fx.home().join("operations").join(call.id.to_string());
    assert!(dir.exists());
    wait_for_requests(&fx.harness, 1).await;
    // The fake's turn ends at once; an agent is closed once it has.
    let agent = call.agent_id.unwrap();
    wait_until(|| !fx.state.service.turn_in_flight(agent)).await;
    fx.state.service.close_agent(agent).await.unwrap();
    wait_until(|| !dir.exists()).await;
}

/// Ends the process whose id `pid_file` holds.
/// The fake engine's control folder: [`LetGo::now`], and the guard's drop, end its hold.
struct LetGo(PathBuf);

impl LetGo {
    /// Empties `hang` and kills the held call's `sleep`, whose process id file is removed first,
    /// so a second time kills nothing. Never panics: it runs in a drop.
    fn now(&self) {
        let _ = std::fs::write(self.0.join("hang"), "");
        let child = self.0.join("hang.child.pid");
        if let Ok(pid) = std::fs::read_to_string(&child) {
            let _ = std::fs::remove_file(&child);
            let _ = std::process::Command::new("kill")
                .args(["-9", pid.trim()])
                .status();
        }
    }
}

impl Drop for LetGo {
    fn drop(&mut self) {
        self.now();
    }
}

// A test that gives up on a hold leaves no `sleep 600` behind.
#[test]
fn a_dropped_guard_ends_the_fake_engine_s_hold() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"));
    let write = |name: &str, text: &str| {
        std::fs::write(dir.path().join(name), text).unwrap_or_else(|e| panic!("{name}: {e}"));
    };
    write("hang", "run");
    let mut sleep = std::process::Command::new("sleep")
        .arg("600")
        .spawn()
        .unwrap_or_else(|e| panic!("no sleep: {e}"));
    write("hang.child.pid", &format!("{}\n", sleep.id()));
    drop(LetGo(dir.path().to_owned()));
    let began = Instant::now();
    let ended = loop {
        match sleep.try_wait() {
            Ok(Some(_)) => break true,
            _ if began.elapsed() >= WAIT => break false,
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    if !ended {
        let _ = sleep.kill();
        let _ = sleep.wait();
    }
    assert!(ended, "the held sleep still runs");
    let hang =
        std::fs::read_to_string(dir.path().join("hang")).unwrap_or_else(|e| panic!("no hang: {e}"));
    assert_eq!(hang, "", "the hold is still asked for");
}

// The program's start gate is held while a container call's environment is resolved only, so a
// change of the program's sign-in made while the clone runs (up to ten minutes) is not refused.
#[tokio::test]
async fn a_sign_in_change_is_not_refused_while_a_container_call_s_clone_runs() {
    let fx = ops_fixture_with_containers().await;
    let op = fx
        .operations()
        .create(dataset_op("Sweep", "{count}"))
        .await
        .unwrap();
    let fake = fx.fake();
    let let_go = LetGo(fake.dir().to_owned());
    fake.set("hang", "run");
    let calling = tokio::spawn({
        let ops = fx.operations();
        let req = view_call_in(&fx, false);
        async move { ops.call(&op.id, req).await }
    });
    let held = fake.dir().join("hang.pid");
    // The wait ends because the call either reaches its clone, which the engine holds, or ends;
    // a loaded computer only makes it longer, so its one bound is the clone's own.
    tokio::time::timeout(CONTAINER_CLONE_TIMEOUT, async {
        while !(held.exists() || calling.is_finished()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("the call neither reached its clone nor ended"));
    assert!(held.exists(), "the call ended before its clone");
    let quiet = tokio::time::timeout(
        Duration::from_secs(2),
        fx.state.service.quiet_program(AgentProgram::ClaudeCode),
    )
    .await
    .map(|quiet| {
        quiet
            .map(drop)
            .map_err(|e| e.status_and_code().1.to_owned())
    });
    // The clone is let go, and the call ends with it, before anything is asserted.
    let_go.now();
    let answer = tokio::time::timeout(WAIT, calling)
        .await
        .unwrap_or_else(|_| panic!("the call did not end"))
        .unwrap_or_else(|e| panic!("the call's task failed: {e}"));
    assert_eq!(
        quiet,
        Ok(Ok(())),
        "the sign-in change waited or was refused"
    );
    let Ok(CallAnswer::Started(call)) = answer else {
        panic!("the call did not start: {:?}", answer.err())
    };
    let agent = fx
        .state
        .store
        .get_agent(call.agent_id.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent.isolation, Isolation::Container);
    // The records are in the message: a container agent reads no folder of this computer.
    let dir = fx.home().join("operations").join(call.id.to_string());
    assert!(!dir.exists());
}

#[tokio::test]
async fn a_call_names_its_agent_before_the_message_is_sent() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("smithagents.db");
    let store = Store::open(&db).await.unwrap();
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap();
    // The call's row as each message of an agent is written, first the one the call sends.
    sqlx::query("CREATE TABLE seen_at_send (call_id TEXT, state TEXT, agent_id TEXT)")
        .execute(&raw)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TRIGGER note_at_send AFTER INSERT ON messages BEGIN \
         INSERT INTO seen_at_send SELECT id, state, agent_id FROM operation_calls; END",
    )
    .execute(&raw)
    .await
    .unwrap();
    let fx = ops_fixture_on(store).await;
    let op = fx
        .operations()
        .create(dataset_op("Sweep", "{count}"))
        .await
        .unwrap();
    let CallAnswer::Started(call) = fx
        .operations()
        .call(&op.id, view_call_in(&fx, false))
        .await
        .unwrap()
    else {
        panic!("started")
    };
    let agent = call.agent_id.unwrap();
    let (at_send, state, named): (String, String, Option<String>) =
        sqlx::query_as("SELECT call_id, state, agent_id FROM seen_at_send ORDER BY rowid LIMIT 1")
            .fetch_one(&raw)
            .await
            .unwrap();
    assert_eq!(
        (at_send.as_str(), state.as_str(), named.as_deref()),
        (
            call.id.to_string().as_str(),
            "starting",
            Some(agent.to_string().as_str())
        )
    );
    // A daemon that stops there leaves the row so; its message was recorded, so the next
    // start marks it started with its agent, and its records folder stays while the agent is
    // open.
    wait_for_requests(&fx.harness, 1).await;
    wait_until(|| !fx.state.service.turn_in_flight(agent)).await;
    sqlx::query("UPDATE operation_calls SET state = ?, agent_id = ? WHERE id = ?")
        .bind(&state)
        .bind(&named)
        .bind(call.id.to_string())
        .execute(&raw)
        .await
        .unwrap();
    let store = &fx.state.store;
    fx.operations()
        .recover(&fx.state.tasks)
        .await
        .unwrap_or_else(|e| panic!("the start step failed: {e}"));
    let paths = Paths { home: fx.home() };
    sweep_call_dirs(store, &paths).await.unwrap();
    let folder = paths.operation_call_dir(call.id);
    assert!(
        folder.is_dir(),
        "the folder of an open agent's call was removed"
    );
    let back = store.call(call.id).await.unwrap().unwrap();
    assert_eq!(
        (back.state, back.agent_id, back.reason.as_deref()),
        (CallState::Started, Some(agent), None)
    );
    let kept = store.get_agent(agent).await.unwrap().unwrap();
    assert_eq!(
        kept.closed_at, None,
        "the agent sent its message was closed"
    );
    // It goes once the agent is closed.
    fx.state.service.close_agent(agent).await.unwrap();
    wait_until(|| !folder.exists()).await;
}

// What a stopped daemon left before any message was sent: a `chat` call naming an agent
// never sent its message, one that made no agent, and an `intent` call whose intent was not
// made. The next start fails each with the sentence of what was not done, and closes the
// agent.
#[tokio::test]
async fn calls_left_starting_with_nothing_sent_are_failed_and_their_agent_closed() {
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(dataset_op("Sweep", "{count}"))
        .await
        .unwrap();
    let agent = fx.agent_in(fx.repo.id).await.id;
    let now = Utc::now();
    let left = |outcome, agent_id| OperationCall {
        id: OperationCallId::new(),
        operation_id: op.id.clone(),
        label: "Sweep".into(),
        started_by: CallStarter::Person,
        state: CallState::Starting,
        outcome,
        agent_id,
        intent_id: None,
        records: Vec::new(),
        record_count: 0,
        left_out: 0,
        reason: None,
        created_at: now,
        updated_at: now,
    };
    let calls = [
        left(OperationOutcome::Chat, Some(agent)),
        left(OperationOutcome::Chat, None),
        left(OperationOutcome::Intent, None),
    ];
    let store = &fx.state.store;
    for call in &calls {
        assert!(store.insert_call(call, &[], false).await.unwrap());
    }
    fx.operations()
        .recover(&fx.state.tasks)
        .await
        .unwrap_or_else(|e| panic!("the start step failed: {e}"));
    let mut back = Vec::new();
    for call in &calls {
        let call = store.call(call.id).await.unwrap().unwrap();
        back.push((call.state, call.agent_id, call.reason));
    }
    let failed = |agent, reason: &str| (CallState::Failed, agent, Some(reason.to_owned()));
    assert_eq!(
        back,
        [
            failed(Some(agent), STOPPED_BEFORE_START),
            failed(None, STOPPED_BEFORE_START),
            failed(None, STOPPED_BEFORE_INTENT),
        ]
    );
    // Closed on the daemon's task scope, after the start step.
    assert!(
        closed_soon(store, agent, NO_ENGINE_BOUND).await,
        "the agent never sent its message is still open"
    );
}

// A close at an earlier start that failed, or that a stop cut short, left the agent open: the
// next start closes it.
#[tokio::test]
async fn an_agent_left_open_by_an_earlier_start_is_closed_at_the_next() {
    let fx = ops_fixture().await;
    let agent = fx.agent_in(fx.repo.id).await.id;
    let mut call = left_starting("made-up-operation", Some(agent));
    (call.state, call.reason) = (CallState::Failed, Some(STOPPED_BEFORE_START.to_owned()));
    let store = &fx.state.store;
    assert!(store.insert_call(&call, &[], false).await.unwrap());
    fx.operations()
        .recover(&fx.state.tasks)
        .await
        .unwrap_or_else(|e| panic!("the start step failed: {e}"));
    assert!(
        closed_soon(store, agent, NO_ENGINE_BOUND).await,
        "the agent left open is still open"
    );
}

/// The most a start test waits for a condition: the engine's own bound on a step of an agent's
/// life (a container's clone), not a short one a loaded computer can pass. The condition ends the
/// wait; the bound only ends a hang.
const START_BOUND: Duration = CONTAINER_CLONE_TIMEOUT;

/// The most a start test waits for the close of an agent no engine runs (a worktree agent's):
/// long past any loaded computer's close, short of the engine's bound, so a close that hangs
/// fails within a minute.
const NO_ENGINE_BOUND: Duration = Duration::from_secs(60);

/// Waits until `done`, looking every 10 ms, for at most [`START_BOUND`]; panics with `what`
/// past it.
async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < START_BOUND, "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Whether `agent` is closed, looking every 10 ms for at most `bound`.
async fn closed_soon(store: &Store, agent: AgentId, bound: Duration) -> bool {
    let began = Instant::now();
    while began.elapsed() < bound {
        let read = store
            .get_agent(agent)
            .await
            .unwrap_or_else(|e| panic!("the agent did not read: {e}"));
        if read.is_some_and(|a| a.closed_at.is_some()) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

/// A `chat` call of `op` by a person, left `starting` by a stopped daemon,
/// naming `agent`.
fn left_starting(op: &str, agent: Option<AgentId>) -> OperationCall {
    let now = Utc::now();
    OperationCall {
        id: OperationCallId::new(),
        operation_id: op.to_owned(),
        label: "Sweep".into(),
        started_by: CallStarter::Person,
        state: CallState::Starting,
        outcome: OperationOutcome::Chat,
        agent_id: agent,
        intent_id: None,
        records: Vec::new(),
        record_count: 0,
        left_out: 0,
        reason: None,
        created_at: now,
        updated_at: now,
    }
}

// A container agent's close runs the engine, which can take minutes: the start step leaves the
// closes of the agents never sent their message to the daemon's task scope.
#[tokio::test]
async fn a_start_does_not_wait_for_the_close_of_an_agent_never_sent_its_message() {
    let fx = ops_fixture_with_containers().await;
    let agent = fx
        .state
        .service
        .create_agent_with_program(fx.repo.id, None, None, Some(Isolation::Container))
        .await
        .unwrap_or_else(|e| panic!("the agent was not made: {e}"));
    assert_eq!(agent.isolation, Isolation::Container);
    let call = left_starting("made-up-operation", Some(agent.id));
    let store = &fx.state.store;
    assert!(store.insert_call(&call, &[], false).await.unwrap());
    // The engine holds the close where it first asks for the agent's volumes.
    let fake = fx.fake();
    let let_go = LetGo(fake.dir().to_owned());
    fake.set("hang", "volume");
    let held = fake.dir().join("hang.pid");
    let recovering = tokio::spawn({
        let ops = fx.operations();
        let tasks = fx.state.tasks.clone();
        async move { ops.recover(&tasks).await }
    });
    // Whichever comes first: the start step's end, or the close held by the engine.
    until(
        "neither the start step ended nor the close was held",
        || recovering.is_finished() || held.exists(),
    )
    .await;
    let returned_first = recovering.is_finished();
    until("the close was never held", || held.exists()).await;
    // The close is let go before anything is asserted.
    let_go.now();
    assert!(
        returned_first,
        "the start step waited for the agent's close"
    );
    tokio::time::timeout(START_BOUND, recovering)
        .await
        .unwrap_or_else(|_| panic!("the start step did not end"))
        .unwrap_or_else(|e| panic!("the start step's task failed: {e}"))
        .unwrap_or_else(|e| panic!("the start step failed: {e}"));
    let back = store.call(call.id).await.unwrap().unwrap();
    assert_eq!(
        (back.state, back.reason.as_deref()),
        (CallState::Failed, Some(STOPPED_BEFORE_START))
    );
    assert!(
        closed_soon(store, agent.id, START_BOUND).await,
        "the agent is still open"
    );
}

// A daemon that stopped after an `intent` call's intent was made, and before the call was
// written `started`, left the call `starting` with no intent: the next start finds the intent
// by its origin.
#[tokio::test]
async fn an_intent_made_before_a_stop_is_found_by_its_origin_at_the_next_start() {
    let logs = common::logs::logs();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("smithagents.db");
    let store = Store::open(&db).await.unwrap();
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap();
    let fx = ops_fixture_on(store).await;
    let op = intent_op(&fx).await;
    let mut made = Vec::new();
    for _ in 0..2 {
        let CallAnswer::Started(call) = fx
            .operations()
            .call(&op, view_call_in(&fx, false))
            .await
            .unwrap()
        else {
            panic!("started")
        };
        made.push((call.id, call.intent_id.unwrap()));
    }
    let left_so = |call: OperationCallId| {
        sqlx::query("UPDATE operation_calls SET state = 'starting', intent_id = NULL WHERE id = ?")
            .bind(call.to_string())
            .execute(&raw)
    };
    let ((found, intent), (lost, unreadable)) = (made[0], made[1]);
    left_so(found).await.unwrap();
    left_so(lost).await.unwrap();
    // The second's intent has an origin this build cannot read.
    sqlx::query("UPDATE intents SET origin_json = '{not json' WHERE id = ?")
        .bind(unreadable.to_string())
        .execute(&raw)
        .await
        .unwrap();
    let store = &fx.state.store;
    fx.operations()
        .recover(&fx.state.tasks)
        .await
        .unwrap_or_else(|e| panic!("the start step failed: {e}"));
    let back = store.call(found).await.unwrap().unwrap();
    assert_eq!(
        (back.state, back.intent_id, back.reason),
        (CallState::Started, Some(intent), None)
    );
    let back = store.call(lost).await.unwrap().unwrap();
    assert_eq!(
        (back.state, back.intent_id, back.reason.as_deref()),
        (CallState::Failed, None, Some(STOPPED_BEFORE_INTENT))
    );
    // The start's line counts a call whose intent was made, with no message sent.
    let said = logs.lines_with(&[
        "calls of prompt-based operations left starting whose agent was sent its message \
         or whose intent was made were marked started",
        "count=1",
    ]);
    assert!(!said.is_empty(), "the start's line is not there");
}

#[tokio::test]
async fn a_container_call_reads_the_agent_s_environment_once() {
    let fx = ops_fixture_with_containers().await;
    let op = fx
        .operations()
        .create(dataset_op("Sweep", "{count}"))
        .await
        .unwrap();
    let before = fx.env_reads();
    let answer = fx.operations().call(&op.id, view_call_in(&fx, false)).await;
    let Ok(CallAnswer::Started(call)) = answer else {
        panic!("the call did not start: {:?}", answer.err())
    };
    let agent = fx
        .state
        .store
        .get_agent(call.agent_id.unwrap_or_else(|| panic!("no agent")))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agent.isolation, Isolation::Container);
    // Resolved once for the call, and handed to the container's check and the message.
    assert_eq!(fx.env_reads() - before, 1);
}

#[tokio::test]
async fn an_agent_whose_records_cannot_be_written_is_closed_and_its_call_failed() {
    let logs = common::logs::logs();
    let fx = ops_fixture().await;
    let op = fx
        .operations()
        .create(dataset_op("Sweep", "Sort {count} tickets."))
        .await
        .unwrap();
    // A file where the records' folders go.
    let operations = fx.home().join("operations");
    if operations.exists() {
        std::fs::remove_dir_all(&operations).unwrap();
    }
    std::fs::write(&operations, b"").unwrap();
    let e = fx
        .operations()
        .call(&op.id, view_call_in(&fx, false))
        .await
        .unwrap_err();
    assert_eq!(e.code(), "internal");
    let calls = fx
        .state
        .store
        .calls(&OperationCallsQuery::default())
        .await
        .unwrap();
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.state, CallState::Failed);
    assert_eq!(
        call.reason.as_deref(),
        Some("the operation's agent could not be started: internal error")
    );
    let agent = fx
        .state
        .store
        .get_agent(call.agent_id.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(agent.closed_at.is_some(), "the agent was left open");
    assert!(fx.harness.requests().is_empty(), "a message was sent");
    assert!(fx.published().iter().any(|e| matches!(
        &e.kind,
        EventKind::OperationCallUpdated(c) if c.id == call.id && c.state == CallState::Failed
    )));
    // Said by the call's id and a fixed code.
    let said = logs.lines_with(&[
        "a call of a prompt-based operation failed",
        &call.id.to_string(),
    ]);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("reason=\"io\""), "{said:?}");
}

/// Polish passes started, recorded and never run: the intent stays where
/// its creation left it.
#[derive(Default)]
struct PolishStarts(Mutex<Vec<(IntentId, u8)>>);

impl PolishRunner for PolishStarts {
    fn start(&self, id: IntentId, pass: u8) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((id, pass));
    }
}

#[tokio::test]
async fn the_intent_outcome_seeds_an_intent_with_the_message_and_begins_polish() {
    let fx = ops_fixture().await;
    let polish = Arc::new(PolishStarts::default());
    fx.state.intents.set_polish_runner(polish.clone());
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            program: Some(AgentProgram::Codex),
            ..dataset_op("Plan", "Plan the work for these {count} tickets.")
        })
        .await
        .unwrap();
    let CallAnswer::Preview(preview) = fx
        .operations()
        .call(&op.id, view_call_in(&fx, true))
        .await
        .unwrap()
    else {
        panic!("a preview")
    };
    let CallAnswer::Started(call) = fx
        .operations()
        .call(&op.id, view_call_in(&fx, false))
        .await
        .unwrap()
    else {
        panic!("started")
    };
    assert_eq!(
        (call.agent_id.is_some(), call.intent_id.is_some()),
        (false, true),
        "an intent operation runs as chat"
    );
    let intent = fx.state.intents.get(call.intent_id.unwrap()).await.unwrap();
    assert!(intent
        .seed
        .text
        .starts_with("Plan the work for these 5 tickets."));
    assert!(intent.seed.text.contains("BEGIN RECORDS FROM Tickets"));
    // The composed message, byte for byte: the records in it, no file.
    assert_eq!(intent.seed.text, preview.message);
    assert!(!preview.records_in_file);
    let origin = intent.operation_origin().unwrap();
    assert_eq!(
        (origin.call_id, origin.record_count, origin.records.len()),
        (call.id, 5, 5)
    );
    assert_eq!(intent.program, Some(AgentProgram::Codex));
    assert_eq!(intent.repo_id, fx.repo.id);
    assert_eq!(call.state, CallState::Started);
    assert!(!fx
        .home()
        .join("operations")
        .join(call.id.to_string())
        .exists());
    assert!(matches!(intent.phase, Phase::Polishing { pass: 1 }));
    assert_eq!(
        *polish.0.lock().unwrap_or_else(PoisonError::into_inner),
        [(intent.id, 1)]
    );
    // No agent is made and no message sent: the intent's own start makes one.
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
    assert!(fx.harness.requests().is_empty());
    let stored = fx
        .state
        .store
        .calls(&OperationCallsQuery::default())
        .await
        .unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(
        (stored[0].state, stored[0].intent_id, stored[0].agent_id),
        (CallState::Started, Some(intent.id), None)
    );
    assert!(fx.published().iter().any(|e| matches!(
        &e.kind,
        EventKind::OperationCallUpdated(c) if c.id == call.id && c.intent_id == Some(intent.id)
    )));
}

#[tokio::test]
async fn an_intent_that_cannot_be_made_fails_its_call_and_says_so() {
    let logs = common::logs::logs();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("smithagents.db");
    let store = Store::open(&db).await.unwrap();
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap();
    let fx = ops_fixture_on(store).await;
    fx.state
        .intents
        .set_polish_runner(Arc::new(PolishStarts::default()));
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..dataset_op("Plan", "Plan the work for these {count} tickets.")
        })
        .await
        .unwrap();
    // The database refuses every new intent, with a text of its own.
    sqlx::query(
        "CREATE TRIGGER no_intents BEFORE INSERT ON intents \
         BEGIN SELECT RAISE(ABORT, 'sekrit row text'); END",
    )
    .execute(&raw)
    .await
    .unwrap();
    let e = fx
        .operations()
        .call(&op.id, view_call_in(&fx, false))
        .await
        .unwrap_err();
    // The store's own text stays out of the answer and the call.
    assert_eq!(
        (e.code(), e.message()),
        ("internal", "internal error".into())
    );
    let calls = fx
        .state
        .store
        .calls(&OperationCallsQuery::default())
        .await
        .unwrap();
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(
        (call.state, call.agent_id, call.intent_id),
        (CallState::Failed, None, None)
    );
    assert_eq!(
        call.reason.as_deref(),
        Some("the operation's intent could not be made: internal error")
    );
    assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
    assert!(fx.published().iter().any(|e| matches!(
        &e.kind,
        EventKind::OperationCallUpdated(c) if c.id == call.id && c.state == CallState::Failed
    )));
    let said = logs.lines_with(&[
        "a call of a prompt-based operation failed",
        &call.id.to_string(),
    ]);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("reason=\"database\""), "{said:?}");
    assert!(!said[0].contains("sekrit"), "{said:?}");
}

/// An `intent` operation on the ticket view of `fx`, made, with polish
/// passes recorded and never run.
async fn intent_op(fx: &operations_support::OpsFx) -> String {
    fx.state
        .intents
        .set_polish_runner(Arc::new(PolishStarts::default()));
    fx.operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..dataset_op("Plan", "Plan the work for these {count} tickets.")
        })
        .await
        .unwrap_or_else(|e| panic!("the operation was not made: {e}"))
        .id
}

#[tokio::test]
async fn an_intent_operation_naming_no_program_gives_its_intent_this_daemon_s_default() {
    let fx = ops_fixture().await;
    let defaults = AgentDefaults {
        program: AgentProgram::Codex,
        ..AgentDefaults::default()
    };
    fx.state
        .store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap();
    let op = intent_op(&fx).await;
    let CallAnswer::Started(call) = fx
        .operations()
        .call(&op, view_call_in(&fx, false))
        .await
        .unwrap()
    else {
        panic!("started")
    };
    let intent = fx.state.intents.get(call.intent_id.unwrap()).await.unwrap();
    // The program read at the call, not one read again when its agent starts.
    assert_eq!(intent.program, Some(AgentProgram::Codex));
}

#[tokio::test]
async fn an_intent_made_whose_call_cannot_be_written_started_is_kept_and_said() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("smithagents.db");
    let store = Store::open(&db).await.unwrap();
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap();
    let fx = ops_fixture_on(store).await;
    let op = intent_op(&fx).await;
    // The database refuses to write a call `started`, and only that.
    sqlx::query(
        "CREATE TRIGGER no_started BEFORE UPDATE ON operation_calls \
         WHEN NEW.state = 'started' BEGIN SELECT RAISE(ABORT, 'sekrit row text'); END",
    )
    .execute(&raw)
    .await
    .unwrap();
    let e = fx
        .operations()
        .call(&op, view_call_in(&fx, false))
        .await
        .unwrap_err();
    assert_eq!(
        (e.code(), e.message()),
        ("internal", "internal error".into())
    );
    let calls = fx
        .state
        .store
        .calls(&OperationCallsQuery::default())
        .await
        .unwrap();
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    let made = call
        .intent_id
        .unwrap_or_else(|| panic!("the call lost its intent"));
    assert_eq!((call.state, call.agent_id), (CallState::Failed, None));
    assert_eq!(
        call.reason.as_deref(),
        Some("the operation's intent was made, but its call could not be recorded")
    );
    // The intent stays, for the person to find.
    fx.state.intents.get(made).await.unwrap();
}

#[tokio::test]
async fn an_intent_operation_by_hand_asks_nothing_of_the_program() {
    // Its polish and its start ask, as for every intent: neither a refused sign-in nor a held
    // program stops the intent being made.
    let refused = ops_fixture_with_env(Err(REFUSED_ENV.to_owned())).await;
    let held = ops_fixture_with_programs().await;
    held.programs()
        .set_hold(AgentProgram::ClaudeCode, HoldReason::Refused, None, None)
        .await
        .unwrap();
    for fx in [&refused, &held] {
        let op = intent_op(fx).await;
        let answer = fx.operations().call(&op, view_call_in(fx, false)).await;
        let Ok(CallAnswer::Started(call)) = answer else {
            panic!("the intent was not made: {:?}", answer.err())
        };
        assert_eq!(
            (call.agent_id.is_some(), call.intent_id.is_some()),
            (false, true)
        );
        assert!(fx.state.store.list_agents(true).await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn an_intent_on_records_past_the_message_s_bound_says_how_many_are_not_given() {
    let fx = ops_fixture_with_big_items(3).await;
    fx.state
        .intents
        .set_polish_runner(Arc::new(PolishStarts::default()));
    let op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..big_dataset_op()
        })
        .await
        .unwrap();
    let req = |preview| OperationCallRequest {
        target: big_view(),
        repository: Some(fx.repo.id),
        preview,
    };
    let CallAnswer::Preview(preview) = fx.operations().call(&op.id, req(true)).await.unwrap()
    else {
        panic!("a preview")
    };
    let CallAnswer::Started(call) = fx.operations().call(&op.id, req(false)).await.unwrap() else {
        panic!("started")
    };
    let intent = fx.state.intents.get(call.intent_id.unwrap()).await.unwrap();
    // The seed is the message, its left-out line counted inside an intent's seed.
    assert_eq!(intent.seed.text, preview.message);
    assert!(
        intent
            .seed
            .text
            .ends_with("The message holds at most 200 KiB, so the last 3 records are not given."),
        "{}",
        intent.seed.text.len()
    );
}
