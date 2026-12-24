//! Migration 0023's tables through the store: a person's prompt-based
//! operations, the operation a monitor runs when it alerts and each call of an
//! operation; with them, an agent's own model and thinking level (migration
//! 0022's) and the caps' defaults (the operations' rows' `operations.rs`, the agents' rows'
//! `agents.rs`, `store/settings.rs`).

use chrono::{DateTime, TimeDelta, Utc};
use helmsmith_protocol::agent::{
    Agent, AgentProgram, AgentState, Effort, Isolation, Repo, Role, SourceControl,
};
use helmsmith_protocol::ids::{AgentId, AlertId, IntentId, OperationCallId, RepoId};
use helmsmith_protocol::palette::palette;
use helmsmith_protocol::plugin::RecordRef;
use helmsmith_protocol::prompt_operation::{
    CallStarter, CallState, CapSetting, NewPromptOperation, OnAlert, OperationAppliesTo,
    OperationCall, OperationCallsQuery, OperationCaps, OperationOutcome, OperationScope,
    OperationTarget,
};
use helmsmith_runtime::agents::rows::{
    agents::{AgentRows, AgentTurnSettings},
    messages::MessageRows,
};
use helmsmith_runtime::operations::rows::operations::{
    AutomaticInFlight, OperationRows, SettledCalls,
};
use helmsmith_runtime::repositories::rows::repos::RepoRows;
use helmsmith_runtime::store::{Store, StoreError};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::SqlitePool;
use tempfile::TempDir;

#[path = "common/logs.rs"]
mod logs;

async fn memory() -> Store {
    Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("the in-memory store did not open: {e}"))
}

/// A store on a file, and a second pool on that file for the test's own SQL
/// (writing a row this build cannot read, and reading what the store wrote).
async fn on_disk() -> (TempDir, Store, SqlitePool) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let db = dir.path().join("smithagents.db");
    let store = Store::open(&db)
        .await
        .unwrap_or_else(|e| panic!("the store did not open: {e}"));
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap_or_else(|e| panic!("the second pool did not open: {e}"));
    (dir, store, raw)
}

fn new_op(label: &str) -> NewPromptOperation {
    NewPromptOperation {
        label: label.into(),
        applies_to: OperationAppliesTo {
            target: OperationTarget::Resource {
                plugin_id: "github".into(),
                resource: "issue".into(),
            },
            scope: OperationScope::Row,
        },
        prompt: "Look at {row.title}".into(),
        outcome: OperationOutcome::Chat,
        repository: None,
        program: None,
        model: None,
        effort: None,
        record_cap: CapSetting::Default,
    }
}

/// A `chat` call on `alert`, by monitor `m`, made now.
fn call_of(alert: AlertId, state: CallState) -> OperationCall {
    let now = Utc::now();
    OperationCall {
        id: OperationCallId::new(),
        operation_id: "op".into(),
        label: "Triage".into(),
        started_by: CallStarter::Alert {
            alert_id: alert,
            monitor_id: "m".into(),
            automatic: true,
        },
        state,
        outcome: OperationOutcome::Chat,
        agent_id: None,
        intent_id: None,
        records: Vec::new(),
        record_count: 0,
        left_out: 0,
        reason: None,
        created_at: now,
        updated_at: now,
    }
}

fn automatic_of(monitor: &str) -> CallStarter {
    CallStarter::Alert {
        alert_id: AlertId::new(),
        monitor_id: monitor.into(),
        automatic: true,
    }
}

fn record(id: &str) -> RecordRef {
    RecordRef {
        plugin_id: "tickets".into(),
        resource: "ticket".into(),
        id: id.into(),
    }
}

async fn raw_insert(raw: &SqlitePool, table: &str, id: &str, json: &str) {
    let now = Utc::now().to_rfc3339();
    let sql = match table {
        "prompt_operations" => {
            "INSERT INTO prompt_operations (id, spec_json, created_at, updated_at) \
             VALUES (?, ?, ?, ?)"
        }
        _ => panic!("no raw insert for {table}"),
    };
    sqlx::query(sql)
        .bind(id)
        .bind(json)
        .bind(&now)
        .bind(&now)
        .execute(raw)
        .await
        .unwrap_or_else(|e| panic!("raw insert into {table}: {e}"));
}

async fn raw_spec(raw: &SqlitePool, id: &str) -> String {
    sqlx::query_scalar("SELECT spec_json FROM prompt_operations WHERE id = ?")
        .bind(id)
        .fetch_one(raw)
        .await
        .unwrap_or_else(|e| panic!("raw read of {id}: {e}"))
}

async fn raw_has_record(raw: &SqlitePool, r: &RecordRef) -> bool {
    let n: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM operation_call_records \
         WHERE plugin_id = ? AND resource = ? AND item_id = ?",
    )
    .bind(&r.plugin_id)
    .bind(&r.resource)
    .bind(&r.id)
    .fetch_one(raw)
    .await
    .unwrap_or_else(|e| panic!("raw read of a record: {e}"));
    n > 0
}

async fn add_repo(store: &Store, path: &str) -> RepoId {
    let repo = Repo {
        id: RepoId::new(),
        path: path.into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    };
    store
        .insert_repo(&repo)
        .await
        .unwrap_or_else(|e| panic!("insert repo: {e}"));
    repo.id
}

async fn add_agent(
    store: &Store,
    repo_id: RepoId,
    created_at: DateTime<Utc>,
    closed_at: Option<DateTime<Utc>>,
) -> AgentId {
    let agent = Agent {
        id: AgentId::new(),
        name: "agent".into(),
        color: palette()[0],
        repo_id,
        worktree_path: "/path/to/worktree".into(),
        branch: Some("agent/one".into()),
        harness_session_id: None,
        state: AgentState::Working,
        created_at,
        closed_at,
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
    store
        .insert_agent(&agent)
        .await
        .unwrap_or_else(|e| panic!("insert agent: {e}"));
    agent.id
}

async fn stored_agent(store: &Store) -> AgentId {
    let repo = add_repo(store, "/path/to/alpha").await;
    add_agent(store, repo, Utc::now(), None).await
}

async fn stored_closed_agent(store: &Store) -> AgentId {
    let repo = add_repo(store, "/path/to/beta").await;
    add_agent(store, repo, Utc::now(), Some(Utc::now())).await
}

#[tokio::test]
async fn a_person_s_operation_is_kept_replaced_and_removed() {
    let store = memory().await;
    let at = Utc::now();
    store
        .insert_user_operation("a", &new_op("Triage"), at)
        .await
        .unwrap();
    assert!(store
        .update_user_operation("a", &new_op("Triage again"), at)
        .await
        .unwrap());
    assert!(!store
        .update_user_operation("nope", &new_op("x"), at)
        .await
        .unwrap());
    assert_eq!(
        store.user_operation("a").await.unwrap().unwrap().new.label,
        "Triage again"
    );
    assert!(store.delete_user_operation("a").await.unwrap());
    assert!(!store.delete_user_operation("a").await.unwrap());
    assert!(store.user_operations().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_unreadable_operation_is_left_out_and_never_written_over() {
    let (_dir, store, raw) = on_disk().await;
    store
        .insert_user_operation("good", &new_op("Good"), Utc::now())
        .await
        .unwrap();
    raw_insert(&raw, "prompt_operations", "bad", "{\"label\": 7}").await;
    let listed: Vec<String> = store
        .user_operations()
        .await
        .unwrap()
        .into_iter()
        .map(|o| o.id)
        .collect();
    assert_eq!(listed, ["good"]);
    assert!(matches!(
        store.user_operation("bad").await,
        Err(StoreError::Corrupt(_))
    ));
    assert_eq!(store.user_operation_count().await.unwrap(), 2);
    assert_eq!(raw_spec(&raw, "bad").await, "{\"label\": 7}");
    // The fixed sentence quotes nothing of the row.
    let Err(e) = store.user_operation("bad").await else {
        panic!("an unreadable operation read");
    };
    assert_eq!(
        e.to_string(),
        "corrupt stored value: a stored prompt-based operation cannot be read"
    );
    // It may still be removed.
    assert!(store.delete_user_operation("bad").await.unwrap());
    assert_eq!(store.user_operation_count().await.unwrap(), 1);
}

#[tokio::test]
async fn a_monitor_s_follow_up_is_kept_replaced_and_removed() {
    let store = memory().await;
    let at = Utc::now();
    let on = |operation: &str, cap: CapSetting| OnAlert {
        operation_id: operation.into(),
        run_cap: cap,
    };
    store
        .set_follow_up("m1", &on("a", CapSetting::Limit(3)), at)
        .await
        .unwrap();
    store
        .set_follow_up("m2", &on("a", CapSetting::NoLimit), at)
        .await
        .unwrap();
    assert_eq!(
        store.follow_up("m1").await.unwrap(),
        Some(on("a", CapSetting::Limit(3)))
    );
    assert_eq!(store.follow_up("nope").await.unwrap(), None);
    // Plugins' monitors: each counts while its manifest declares it.
    let declared = ["m1".to_owned(), "m2".to_owned()];
    assert_eq!(store.monitors_running("a", &declared).await.unwrap(), 2);
    assert_eq!(
        store.monitors_running("a", &declared[1..]).await.unwrap(),
        1
    );
    assert_eq!(store.monitors_running("a", &[]).await.unwrap(), 0);
    store
        .set_follow_up("m1", &on("b", CapSetting::Default), at)
        .await
        .unwrap();
    assert_eq!(
        store.follow_ups().await.unwrap(),
        vec![
            ("m1".to_owned(), on("b", CapSetting::Default)),
            ("m2".to_owned(), on("a", CapSetting::NoLimit)),
        ]
    );
    assert_eq!(store.monitors_running("a", &declared).await.unwrap(), 1);
    assert!(store.remove_follow_up("m1").await.unwrap());
    assert!(!store.remove_follow_up("m1").await.unwrap());
    assert_eq!(store.follow_ups().await.unwrap().len(), 1);
}

#[tokio::test]
async fn an_unreadable_follow_up_is_left_out_but_still_counted() {
    let (_dir, store, raw) = on_disk().await;
    let at = Utc::now();
    store
        .set_follow_up(
            "good",
            &OnAlert {
                operation_id: "a".into(),
                run_cap: CapSetting::Default,
            },
            at,
        )
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO monitor_follow_ups (monitor_id, operation_id, run_cap_json, updated_at) \
         VALUES ('bad', 'a', 'SECRET', ?)",
    )
    .bind(at.to_rfc3339())
    .execute(&raw)
    .await
    .unwrap();
    let listed: Vec<String> = store
        .follow_ups()
        .await
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(listed, ["good"]);
    let Err(e) = store.follow_up("bad").await else {
        panic!("an unreadable follow-up read");
    };
    assert_eq!(
        e.to_string(),
        "corrupt stored value: a stored follow-up of a monitor cannot be read"
    );
    let declared = ["good".to_owned(), "bad".to_owned()];
    assert_eq!(store.monitors_running("a", &declared).await.unwrap(), 2);
}

// A person's monitor holds its operation whether or not its own row can be read; it is never
// in a plugin's list.
#[tokio::test]
async fn a_person_s_monitor_runs_its_operation_even_unreadable() {
    let (_dir, store, raw) = on_disk().await;
    let at = Utc::now();
    sqlx::query(
        "INSERT INTO monitors (id, spec_json, created_at, updated_at) \
         VALUES ('u1', '{\"label\": SECRET}', ?, ?)",
    )
    .bind(at.to_rfc3339())
    .bind(at.to_rfc3339())
    .execute(&raw)
    .await
    .unwrap();
    let on = OnAlert {
        operation_id: "a".into(),
        run_cap: CapSetting::Default,
    };
    store.set_follow_up("u1", &on, at).await.unwrap();
    assert_eq!(store.monitors_running("a", &[]).await.unwrap(), 1);
}

#[tokio::test]
async fn one_automatic_call_per_alert() {
    let store = memory().await;
    let alert = AlertId::new();
    let first = call_of(alert, CallState::Starting);
    assert!(store.insert_call(&first, &[], true).await.unwrap());
    assert!(!store
        .insert_call(&call_of(alert, CallState::Starting), &[], true)
        .await
        .unwrap());
    // The refused call wrote nothing, not even its row.
    assert_eq!(
        store
            .calls(&OperationCallsQuery::default())
            .await
            .unwrap()
            .len(),
        1
    );
    // A person's call on the same alert's row is not the automatic one.
    assert!(store
        .insert_call(&call_of(alert, CallState::Started), &[], false)
        .await
        .unwrap());
}

#[tokio::test]
async fn automatic_runs_are_counted_over_24_hours_without_the_not_run() {
    let store = memory().await;
    let now = Utc::now();
    for (hours_ago, state, monitor) in [
        (1, CallState::Started, "m"),
        (2, CallState::NotRun, "m"),
        (25, CallState::Started, "m"),
        (3, CallState::Failed, "n"),
    ] {
        let mut c = call_of(AlertId::new(), state);
        c.started_by = automatic_of(monitor);
        c.created_at = now - TimeDelta::hours(hours_ago);
        store.insert_call(&c, &[], true).await.unwrap();
    }
    let since = now - TimeDelta::hours(24);
    assert_eq!(
        store.automatic_runs_since(Some("m"), since).await.unwrap(),
        1
    );
    assert_eq!(store.automatic_runs_since(None, since).await.unwrap(), 2);
}

#[tokio::test]
async fn an_automatic_run_on_a_record_is_found_by_operation_and_day() {
    let store = memory().await;
    let now = Utc::now();
    let t1 = record("T1");
    let auto = |op: &str, state: CallState, hours_ago: i64| {
        let mut c = call_of(AlertId::new(), state);
        c.operation_id = op.into();
        c.started_by = automatic_of("m");
        c.created_at = now - TimeDelta::hours(hours_ago);
        c
    };
    store
        .insert_call(
            &auto("a", CallState::NotRun, 1),
            std::slice::from_ref(&t1),
            true,
        )
        .await
        .unwrap();
    store
        .insert_call(
            &auto("b", CallState::Started, 1),
            std::slice::from_ref(&t1),
            true,
        )
        .await
        .unwrap();
    store
        .insert_call(
            &auto("a", CallState::Failed, 30),
            std::slice::from_ref(&t1),
            true,
        )
        .await
        .unwrap();
    let since = now - TimeDelta::hours(24);
    // Not run, or too old.
    assert!(!store
        .automatic_run_on_record("a", &t1, since, None)
        .await
        .unwrap());
    assert!(store
        .automatic_run_on_record("b", &t1, since, None)
        .await
        .unwrap());
    store
        .insert_call(
            &auto("a", CallState::Failed, 2),
            std::slice::from_ref(&t1),
            true,
        )
        .await
        .unwrap();
    // A failed run counts.
    assert!(store
        .automatic_run_on_record("a", &t1, since, None)
        .await
        .unwrap());
    // A dataset run is claimed with no records and given them once gathered.
    let claimed = auto("c", CallState::Starting, 0);
    store.insert_call(&claimed, &[], true).await.unwrap();
    assert!(!store
        .automatic_run_on_record("c", &t1, since, None)
        .await
        .unwrap());
    store
        .set_call_records(claimed.id, std::slice::from_ref(&t1))
        .await
        .unwrap();
    assert!(store
        .automatic_run_on_record("c", &t1, since, None)
        .await
        .unwrap());
    let t2 = RecordRef {
        id: "T2".into(),
        ..t1.clone()
    };
    // Kept: it has records.
    store
        .set_call_records(claimed.id, std::slice::from_ref(&t2))
        .await
        .unwrap();
    assert!(!store
        .automatic_run_on_record("c", &t2, since, None)
        .await
        .unwrap());
}

#[tokio::test]
async fn what_automatic_calls_hold_now() {
    let store = memory().await;
    let (open, closed) = (
        stored_agent(&store).await,
        stored_closed_agent(&store).await,
    );
    let now = Utc::now();
    let auto = |outcome: OperationOutcome,
                state: CallState,
                agent: Option<AgentId>,
                intent: Option<IntentId>| {
        let mut c = call_of(AlertId::new(), state);
        c.started_by = automatic_of("m");
        (c.outcome, c.agent_id, c.intent_id, c.created_at) = (outcome, agent, intent, now);
        c
    };
    let intent = IntentId::new();
    for c in [
        auto(OperationOutcome::Chat, CallState::Starting, None, None),
        auto(OperationOutcome::Intent, CallState::Starting, None, None),
        auto(OperationOutcome::Intent, CallState::Starting, None, None),
        auto(OperationOutcome::Chat, CallState::Started, Some(open), None),
        auto(
            OperationOutcome::Chat,
            CallState::Started,
            Some(closed),
            None,
        ),
        auto(
            OperationOutcome::Intent,
            CallState::Started,
            None,
            Some(intent),
        ),
        auto(OperationOutcome::Chat, CallState::NotRun, None, None),
    ] {
        store.insert_call(&c, &[], true).await.unwrap();
    }
    // A call by hand is not counted.
    let by_hand = call_of(AlertId::new(), CallState::Starting);
    store.insert_call(&by_hand, &[], false).await.unwrap();
    assert_eq!(
        store
            .automatic_in_flight(now - TimeDelta::hours(24))
            .await
            .unwrap(),
        AutomaticInFlight {
            starting_chat: 1,
            starting_intent: 2,
            chat_agents: vec![open],
            intents: vec![intent]
        }
    );
    // An intent made before `since` is no longer being polished.
    assert!(store
        .automatic_in_flight(now + TimeDelta::hours(1))
        .await
        .unwrap()
        .intents
        .is_empty());
}

#[tokio::test]
async fn a_call_keeps_2000_records_and_shows_20() {
    let (_dir, store, raw) = on_disk().await;
    let refs: Vec<RecordRef> = (0..2500)
        .map(|i| RecordRef {
            plugin_id: "p".into(),
            resource: "issue".into(),
            id: i.to_string(),
        })
        .collect();
    let c = call_of(AlertId::new(), CallState::Started);
    store.insert_call(&c, &refs, false).await.unwrap();
    let back = store.call(c.id).await.unwrap().unwrap();
    assert_eq!(back.records, refs[..20].to_vec());
    let last = RecordRef {
        id: "1999".into(),
        ..refs[0].clone()
    };
    let past = RecordRef {
        id: "2000".into(),
        ..refs[0].clone()
    };
    // No agent on this call.
    assert_eq!(store.calls_on_record(&last, 20).await.unwrap().0.len(), 0);
    assert!(raw_has_record(&raw, &last).await && !raw_has_record(&raw, &past).await);
}

#[tokio::test]
async fn a_call_reads_back_as_written() {
    let store = memory().await;
    let agent = stored_agent(&store).await;
    let intent = IntentId::new();
    let mut c = call_of(AlertId::new(), CallState::Starting);
    c.record_count = 3;
    c.left_out = 1;
    store.insert_call(&c, &[record("T1")], false).await.unwrap();
    let mut back = store.call(c.id).await.unwrap().unwrap();
    // `automatic` is the insert's own say, not the starter's.
    c.started_by = match c.started_by {
        CallStarter::Alert {
            alert_id,
            monitor_id,
            ..
        } => CallStarter::Alert {
            alert_id,
            monitor_id,
            automatic: false,
        },
        other => other,
    };
    c.records = vec![record("T1")];
    assert_eq!(back, c);
    back.state = CallState::Started;
    back.agent_id = Some(agent);
    back.intent_id = Some(intent);
    back.reason = Some("held".into());
    back.updated_at = back.created_at + TimeDelta::seconds(5);
    store.update_call(&back).await.unwrap();
    assert_eq!(store.call(c.id).await.unwrap().unwrap(), back);
    // A person's call has no alert.
    let mut person = call_of(AlertId::new(), CallState::Started);
    person.started_by = CallStarter::Person;
    store.insert_call(&person, &[], false).await.unwrap();
    assert_eq!(
        store.call(person.id).await.unwrap().unwrap().started_by,
        CallStarter::Person
    );
    assert_eq!(store.call(OperationCallId::new()).await.unwrap(), None);
}

#[tokio::test]
async fn a_call_written_again_with_its_records_holds_only_the_new_ones() {
    let (_dir, store, raw) = on_disk().await;
    let agent = stored_agent(&store).await;
    let mut c = call_of(AlertId::new(), CallState::Starting);
    c.started_by = CallStarter::Person;
    c.record_count = 2;
    let first = [record("T1"), record("T2")];
    store.insert_call(&c, &first, false).await.unwrap();
    // Composed again for another place: one record, and the call's agent.
    c.agent_id = Some(agent);
    c.record_count = 1;
    c.left_out = 1;
    c.records = vec![record("T3")];
    store
        .update_call_with_records(&c, &[record("T3")])
        .await
        .unwrap();
    assert_eq!(store.call(c.id).await.unwrap().unwrap(), c);
    assert!(raw_has_record(&raw, &record("T3")).await);
    for gone in &first {
        assert!(!raw_has_record(&raw, gone).await, "{gone:?} was kept");
    }
    // The records the call is found by are the new ones.
    assert_eq!(
        store.calls_on_record(&record("T3"), 20).await.unwrap().0,
        [agent]
    );
    assert!(store
        .calls_on_record(&record("T1"), 20)
        .await
        .unwrap()
        .0
        .is_empty());
}

#[tokio::test]
async fn calls_are_listed_by_agent_alert_and_monitor() {
    let store = memory().await;
    let agent = stored_agent(&store).await;
    let alert = AlertId::new();
    let mut on_agent = call_of(AlertId::new(), CallState::Started);
    on_agent.agent_id = Some(agent);
    let on_alert = call_of(alert, CallState::NotRun);
    let mut other_monitor = call_of(AlertId::new(), CallState::Started);
    other_monitor.started_by = automatic_of("n");
    for c in [&on_agent, &on_alert, &other_monitor] {
        store.insert_call(c, &[], true).await.unwrap();
    }
    let ids = |q: OperationCallsQuery| {
        let store = store.clone();
        async move {
            store
                .calls(&q)
                .await
                .unwrap()
                .into_iter()
                .map(|c| c.id)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(
        ids(OperationCallsQuery {
            agent: Some(agent),
            ..Default::default()
        })
        .await,
        [on_agent.id]
    );
    assert_eq!(
        ids(OperationCallsQuery {
            alert: Some(alert),
            ..Default::default()
        })
        .await,
        [on_alert.id]
    );
    assert_eq!(
        ids(OperationCallsQuery {
            monitor: Some("n".into()),
            ..Default::default()
        })
        .await,
        [other_monitor.id]
    );
    assert_eq!(
        ids(OperationCallsQuery {
            limit: Some(2),
            ..Default::default()
        })
        .await
        .len(),
        2
    );
    // A limit of 0 is held to 1.
    assert_eq!(
        ids(OperationCallsQuery {
            limit: Some(0),
            ..Default::default()
        })
        .await
        .len(),
        1
    );
}

#[tokio::test]
async fn calls_made_at_one_instant_list_the_last_written_first() {
    let store = memory().await;
    let at = Utc::now();
    let ids: Vec<OperationCallId> = (0..3).map(|_| OperationCallId::new()).collect();
    for id in &ids {
        let mut c = call_of(AlertId::new(), CallState::NotRun);
        (c.id, c.created_at, c.updated_at) = (*id, at, at);
        store.insert_call(&c, &[], true).await.unwrap();
    }
    let listed: Vec<_> = store
        .calls(&OperationCallsQuery::default())
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(listed, ids.into_iter().rev().collect::<Vec<_>>());
}

#[tokio::test]
async fn calls_left_starting_are_settled_by_what_was_made_at_a_start() {
    let store = memory().await;
    let repo = add_repo(&store, "/path/to/delta").await;
    let now = Utc::now();
    let sent = add_agent(&store, repo, now, None).await;
    store
        .append_message(sent, Role::User, "Sort 3 tickets.")
        .await
        .unwrap();
    let unsent = add_agent(&store, repo, now, None).await;
    // An answer alone is no message the call sent.
    store
        .append_message(unsent, Role::Assistant, "Ready.")
        .await
        .unwrap();
    let closed = add_agent(&store, repo, now, Some(now)).await;
    let call = |outcome, agent: Option<AgentId>, intent: Option<IntentId>| {
        let mut c = call_of(AlertId::new(), CallState::Starting);
        (c.outcome, c.agent_id, c.intent_id) = (outcome, agent, intent);
        c
    };
    let chat = OperationOutcome::Chat;
    let intent = OperationOutcome::Intent;
    let made = [
        call(chat, Some(sent), None),
        call(chat, Some(unsent), None),
        call(chat, Some(closed), None),
        call(chat, None, None),
        call(intent, None, None),
        call(intent, None, Some(IntentId::new())),
    ];
    let done = call_of(AlertId::new(), CallState::Started);
    for c in made.iter().chain([&done]) {
        store.insert_call(c, &[], true).await.unwrap();
    }
    let (agent_reason, intent_reason) = ("no agent message", "no intent");
    let settled = store
        .settle_starting_calls(agent_reason, intent_reason, Utc::now())
        .await
        .unwrap();
    assert_eq!(
        settled,
        SettledCalls {
            started: 2,
            failed: 4,
            unsent: vec![unsent],
        }
    );
    let mut back = Vec::new();
    for c in &made {
        let c = store.call(c.id).await.unwrap().unwrap();
        back.push((c.state, c.agent_id, c.reason));
    }
    let failed = |agent, reason: &str| (CallState::Failed, agent, Some(reason.to_owned()));
    assert_eq!(
        back,
        [
            (CallState::Started, Some(sent), None),
            failed(Some(unsent), agent_reason),
            failed(Some(closed), agent_reason),
            failed(None, agent_reason),
            failed(None, intent_reason),
            (CallState::Started, None, None),
        ]
    );
    assert_eq!(
        store.call(done.id).await.unwrap().unwrap().state,
        CallState::Started
    );
    // Nothing is left starting, so a second start settles nothing; the agent still open is
    // listed again, so its close is tried again.
    assert_eq!(
        store
            .settle_starting_calls(agent_reason, intent_reason, Utc::now())
            .await
            .unwrap(),
        SettledCalls {
            unsent: vec![unsent],
            ..SettledCalls::default()
        }
    );
}

// A close made at a start can fail, or a stop can cut it short: each start lists again the open
// agents of the calls failed because the daemon stopped before their agent was started. Never
// one a person has messaged since, nor that of a call failed for another reason.
#[tokio::test]
async fn each_start_lists_again_the_open_agents_of_calls_failed_before_their_agent_started() {
    let store = memory().await;
    let repo = add_repo(&store, "/path/to/epsilon").await;
    let now = Utc::now();
    let open = add_agent(&store, repo, now, None).await;
    let messaged = add_agent(&store, repo, now, None).await;
    store
        .append_message(messaged, Role::User, "Carry on.")
        .await
        .unwrap();
    let closed = add_agent(&store, repo, now, Some(now)).await;
    let other = add_agent(&store, repo, now, None).await;
    let (agent_reason, intent_reason) = ("no agent message", "no intent");
    let failed = |agent, reason: &str| {
        let mut c = call_of(AlertId::new(), CallState::Failed);
        (c.agent_id, c.reason) = (Some(agent), Some(reason.to_owned()));
        c
    };
    for c in [
        failed(open, agent_reason),
        failed(messaged, agent_reason),
        failed(closed, agent_reason),
        failed(other, "the agent could not be made"),
    ] {
        assert!(store.insert_call(&c, &[], true).await.unwrap());
    }
    for _ in 0..2 {
        assert_eq!(
            store
                .settle_starting_calls(agent_reason, intent_reason, Utc::now())
                .await
                .unwrap(),
            SettledCalls {
                unsent: vec![open],
                ..SettledCalls::default()
            }
        );
    }
}

#[tokio::test]
async fn the_calls_made_on_a_record_give_their_open_agents_and_intents() {
    let store = memory().await;
    let repo = add_repo(&store, "/path/to/gamma").await;
    let now = Utc::now();
    let open = add_agent(&store, repo, now, None).await;
    let closed = add_agent(&store, repo, now, Some(now)).await;
    let older = add_agent(&store, repo, now, None).await;
    let intent = IntentId::new();
    let t1 = record("T1");
    let at = |mut c: OperationCall, agent: Option<AgentId>, intent: Option<IntentId>, mins: i64| {
        (c.agent_id, c.intent_id) = (agent, intent);
        c.created_at = now - TimeDelta::minutes(mins);
        c
    };
    for c in [
        at(
            call_of(AlertId::new(), CallState::Started),
            Some(older),
            None,
            30,
        ),
        at(
            call_of(AlertId::new(), CallState::Started),
            Some(open),
            None,
            10,
        ),
        at(
            call_of(AlertId::new(), CallState::Started),
            Some(closed),
            None,
            5,
        ),
        at(
            call_of(AlertId::new(), CallState::Started),
            None,
            Some(intent),
            1,
        ),
        at(call_of(AlertId::new(), CallState::NotRun), None, None, 0),
    ] {
        store
            .insert_call(&c, std::slice::from_ref(&t1), false)
            .await
            .unwrap();
    }
    // A call on another record is not this one's.
    let mut elsewhere = call_of(AlertId::new(), CallState::Started);
    elsewhere.agent_id = Some(open);
    store
        .insert_call(&elsewhere, &[record("T2")], false)
        .await
        .unwrap();
    let (agents, intents) = store.calls_on_record(&t1, 20).await.unwrap();
    // Newest first; a closed agent is not listed.
    assert_eq!(agents, [open, older]);
    assert_eq!(intents, [intent]);
    assert_eq!(store.calls_on_record(&t1, 1).await.unwrap().0, [open]);
}

#[tokio::test]
async fn finished_calls_are_purged_once_old_and_kept_while_their_agent_is_open() {
    let (_dir, store, raw) = on_disk().await;
    let repo = add_repo(&store, "/path/to/delta").await;
    let now = Utc::now();
    let open = add_agent(&store, repo, now, None).await;
    let closed = add_agent(&store, repo, now, Some(now)).await;
    let old = now - TimeDelta::days(40);
    let make = |state: CallState, agent: Option<AgentId>, created: DateTime<Utc>| {
        let mut c = call_of(AlertId::new(), state);
        (c.agent_id, c.created_at) = (agent, created);
        c
    };
    let no_agent_old = make(CallState::NotRun, None, old);
    let open_old = make(CallState::Started, Some(open), old);
    let closed_old = make(CallState::Started, Some(closed), old);
    let closed_new = make(CallState::Started, Some(closed), now);
    let starting = make(CallState::Starting, None, now);
    for (i, c) in [
        &no_agent_old,
        &open_old,
        &closed_old,
        &closed_new,
        &starting,
    ]
    .into_iter()
    .enumerate()
    {
        store
            .insert_call(c, &[record(&format!("T{i}"))], true)
            .await
            .unwrap();
    }
    let mut finished = store.finished_call_ids().await.unwrap();
    finished.sort();
    let mut expected = vec![no_agent_old.id, closed_old.id, closed_new.id];
    expected.sort();
    assert_eq!(finished, expected);
    let before = now - TimeDelta::days(30);
    assert_eq!(store.purge_operation_calls(before).await.unwrap(), 2);
    for (c, kept) in [
        (&no_agent_old, false),
        (&open_old, true),
        (&closed_old, false),
        (&closed_new, true),
        (&starting, true),
    ] {
        assert_eq!(store.call(c.id).await.unwrap().is_some(), kept);
    }
    // The records of a purged call went with it, and the others' stayed.
    assert!(!raw_has_record(&raw, &record("T0")).await);
    assert!(raw_has_record(&raw, &record("T1")).await);
    assert!(!raw_has_record(&raw, &record("T2")).await);
    assert!(raw_has_record(&raw, &record("T3")).await);
}

#[tokio::test]
async fn the_last_used_repository_is_the_one_of_the_newest_agent() {
    let store = memory().await;
    assert_eq!(store.last_used_repo().await.unwrap(), None);
    let (first, second) = (
        add_repo(&store, "/path/to/epsilon").await,
        add_repo(&store, "/path/to/zeta").await,
    );
    let now = Utc::now();
    add_agent(&store, second, now - TimeDelta::hours(2), None).await;
    add_agent(&store, first, now - TimeDelta::hours(1), Some(now)).await;
    // A closed agent counts: it is the newest.
    assert_eq!(store.last_used_repo().await.unwrap(), Some(first));
    add_agent(&store, second, now, None).await;
    assert_eq!(store.last_used_repo().await.unwrap(), Some(second));
}

#[tokio::test]
async fn an_agent_s_own_turn_settings_and_the_caps_round_trip() {
    let store = memory().await;
    let agent = stored_agent(&store).await;
    assert_eq!(
        store.agent_turn_settings(agent).await.unwrap(),
        AgentTurnSettings::default()
    );
    let own = AgentTurnSettings {
        model: Some("opus".into()),
        effort: Some(Effort::High),
    };
    store.set_agent_turn_settings(agent, &own).await.unwrap();
    assert_eq!(store.agent_turn_settings(agent).await.unwrap(), own);
    assert_eq!(
        store.operation_caps().await.unwrap(),
        OperationCaps {
            record_cap: Some(2000),
            run_cap: Some(5)
        }
    );
    store
        .set_operation_caps(&OperationCaps {
            record_cap: None,
            run_cap: Some(0),
        })
        .await
        .unwrap();
    assert_eq!(
        store.operation_caps().await.unwrap(),
        OperationCaps {
            record_cap: None,
            run_cap: None
        }
    );
}

#[tokio::test]
async fn an_effort_this_build_does_not_know_reads_as_none() {
    let (_dir, store, raw) = on_disk().await;
    let agent = stored_agent(&store).await;
    sqlx::query("UPDATE agents SET model = 'opus', effort = 'ludicrous' WHERE id = ?")
        .bind(agent.to_string())
        .execute(&raw)
        .await
        .unwrap();
    assert_eq!(
        store.agent_turn_settings(agent).await.unwrap(),
        AgentTurnSettings {
            model: Some("opus".into()),
            effort: None
        }
    );
}

/// A call row written as a later build might, with a state this build does
/// not know.
async fn raw_insert_call(raw: &SqlitePool, id: OperationCallId, alert: AlertId, state: &str) {
    let now = Utc::now().to_rfc3339();
    sqlx::query(
        "INSERT INTO operation_calls (id, operation_id, label, started_by, alert_id, monitor_id, \
         automatic, state, outcome, record_count, left_out, created_at, updated_at) \
         VALUES (?, 'op', 'Triage', 'alert', ?, 'm', 1, ?, 'chat', 0, 0, ?, ?)",
    )
    .bind(id.to_string())
    .bind(alert.to_string())
    .bind(state)
    .bind(&now)
    .bind(&now)
    .execute(raw)
    .await
    .unwrap_or_else(|e| panic!("raw insert of a call: {e}"));
}

/// Pins behaviour already present: no red.
#[tokio::test]
async fn an_unreadable_call_is_left_out_answers_corrupt_and_still_counts() {
    let log = logs::logs();
    let (_dir, store, raw) = on_disk().await;
    let good = call_of(AlertId::new(), CallState::Started);
    store.insert_call(&good, &[], true).await.unwrap();
    let bad = OperationCallId::new();
    raw_insert_call(&raw, bad, AlertId::new(), "sleeping").await;
    let listed: Vec<OperationCallId> = store
        .calls(&OperationCallsQuery::default())
        .await
        .unwrap()
        .into_iter()
        .map(|c| c.id)
        .collect();
    assert_eq!(listed, [good.id]);
    let Err(e) = store.call(bad).await else {
        panic!("an unreadable call read");
    };
    assert_eq!(
        e.to_string(),
        "corrupt stored value: a stored operation call cannot be read"
    );
    // It still counts against the caps.
    let since = Utc::now() - TimeDelta::hours(24);
    assert_eq!(store.automatic_runs_since(None, since).await.unwrap(), 2);
    // Listed twice, it is warned about once, by its id.
    store.calls(&OperationCallsQuery::default()).await.unwrap();
    assert_eq!(
        log.lines_with(&[&bad.to_string(), "cannot be read"]).len(),
        1
    );
}

#[tokio::test]
async fn a_call_still_starting_is_never_purged() {
    let store = memory().await;
    let old = Utc::now() - TimeDelta::days(40);
    let mut starting = call_of(AlertId::new(), CallState::Starting);
    starting.created_at = old;
    let mut done = call_of(AlertId::new(), CallState::NotRun);
    done.created_at = old;
    store.insert_call(&starting, &[], true).await.unwrap();
    store.insert_call(&done, &[], true).await.unwrap();
    let purged = store
        .purge_operation_calls(Utc::now() - TimeDelta::days(30))
        .await
        .unwrap();
    assert_eq!(purged, 1);
    assert!(store.call(starting.id).await.unwrap().is_some());
    assert!(store.call(done.id).await.unwrap().is_none());
}

#[tokio::test]
async fn an_agent_or_intent_id_that_cannot_be_read_counts_as_starting() {
    let log = logs::logs();
    let (_dir, store, raw) = on_disk().await;
    let repo = add_repo(&store, "/path/to/gamma").await;
    let agent = add_agent(&store, repo, Utc::now(), None).await;
    sqlx::query("UPDATE agents SET id = 'not-an-agent-id' WHERE id = ?")
        .bind(agent.to_string())
        .execute(&raw)
        .await
        .unwrap();
    let mut chat = call_of(AlertId::new(), CallState::Started);
    chat.agent_id = Some(agent);
    let mut intent = call_of(AlertId::new(), CallState::Started);
    intent.outcome = OperationOutcome::Intent;
    intent.intent_id = Some(IntentId::new());
    for c in [&chat, &intent] {
        store.insert_call(c, &[], true).await.unwrap();
    }
    sqlx::query("UPDATE operation_calls SET agent_id = 'not-an-agent-id' WHERE id = ?")
        .bind(chat.id.to_string())
        .execute(&raw)
        .await
        .unwrap();
    sqlx::query("UPDATE operation_calls SET intent_id = 'not-an-intent-id' WHERE id = ?")
        .bind(intent.id.to_string())
        .execute(&raw)
        .await
        .unwrap();
    let since = Utc::now() - TimeDelta::hours(24);
    let held = store.automatic_in_flight(since).await.unwrap();
    assert_eq!(
        held,
        AutomaticInFlight {
            starting_chat: 1,
            starting_intent: 1,
            chat_agents: vec![],
            intents: vec![]
        }
    );
    // Read again, it is warned about once per call, by the call's id.
    store.automatic_in_flight(since).await.unwrap();
    for id in [chat.id, intent.id] {
        assert_eq!(
            log.lines_with(&[&id.to_string(), "counts as still starting"])
                .len(),
            1
        );
    }
}

#[tokio::test]
async fn a_call_id_made_twice_is_an_error_not_a_second_automatic_run() {
    let store = memory().await;
    let first = call_of(AlertId::new(), CallState::Starting);
    assert!(store.insert_call(&first, &[], true).await.unwrap());
    let mut again = call_of(AlertId::new(), CallState::Starting);
    again.id = first.id;
    assert!(store.insert_call(&again, &[], true).await.is_err());
}
