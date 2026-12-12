//! A person's prompt-based operations and a plugin's, listed, made, changed,
//! deleted and checked, through the operation service over a real plugin
//! manager (`common/operations.rs`).

mod common;
#[path = "common/operations.rs"]
mod operations_support;

use chrono::Utc;
use operations_support::{
    big_dataset_op, big_view, dataset_op, ids, ops_fixture, ops_fixture_on,
    ops_fixture_with_big_items, records_target, row_op, selection_op, shape_dataset_op,
};
use serde_json::json;
use smithagents_core::agent::{AgentProgram, INVALID_MODEL};
use smithagents_core::event::EventKind;
use smithagents_core::ids::RepoId;
use smithagents_core::monitor::{MonitorKind, MonitorTarget, NewMonitor};
use smithagents_core::prompt_operation::{
    CallTarget, CapSetting, NewPromptOperation, OnAlert, OperationTarget, PromptOperationOrigin,
};
use smithagents_server::operations::{record_line, OperationError};
use smithagents_server::store::AlertsQuery;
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
    // A view over the shape is the shape operation's, not a resource operation's.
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
        level: each.then_some(smithagents_core::monitor::AlertLevel::Warn),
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
) -> Vec<smithagents_core::monitor::Alert> {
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
                alert_id: smithagents_core::ids::AlertId::new()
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
