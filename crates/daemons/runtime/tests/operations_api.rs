//! The routes of prompt-based operations, their calls and the caps'
//! defaults, over the operations' shared fixture (`common/operations.rs`):
//! each answer's status, and each refusal's code and fixed sentence.

mod common;
#[path = "common/operations.rs"]
mod operations_support;

use axum::http::{Method, StatusCode};
use chrono::Utc;
use helmsmith_protocol::agent::{AddSourceControl, AgentProgram, Isolation};
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AlertId, RepoId};
use helmsmith_protocol::intent::{AgentDefaults, IsolationSettings};
use helmsmith_protocol::monitor::MonitorKind;
use helmsmith_protocol::program::HoldReason;
use helmsmith_protocol::prompt_operation::{
    CallState, CapSetting, NewPromptOperation, OnAlert, OperationOutcome,
};
use helmsmith_runtime::operations::rows::operations::OperationRows;
use helmsmith_runtime::store::Store;
use operations_support::{
    dataset_op, desk_row_op, ops_fixture, ops_fixture_on, ops_fixture_with_containers,
    ops_fixture_with_follow_ups_sandboxed, ops_fixture_with_programs, ops_fixture_without_repos,
    row_op, selection_op, ticket_monitor, view_call, wait_for_requests, wait_until_settled,
};
use serde_json::{json, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePool};

/// `value` as JSON.
fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or_else(|e| panic!("a test body did not serialize: {e}"))
}

/// The id member of an answer.
fn id_of(answer: &Value) -> String {
    answer["id"]
        .as_str()
        .unwrap_or_else(|| panic!("no id in {answer}"))
        .to_owned()
}

/// A call on ticket `T3`, which names the fixture's repository.
fn on_t3() -> Value {
    json!({"on": "records", "plugin_id": "tickets", "resource": "ticket", "ids": ["T3"]})
}

#[tokio::test]
async fn an_operation_is_made_read_changed_called_and_deleted_through_the_routes() {
    let fx = ops_fixture().await;
    let (status, made) = fx
        .route(
            Method::POST,
            "/v1/prompt-operations",
            Some(to_json(&row_op("Triage", "Triage {row.title}"))),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let id = id_of(&made);
    let path = format!("/v1/prompt-operations/{id}");
    assert_eq!(
        fx.route(Method::GET, &path, None).await,
        (StatusCode::OK, made.clone())
    );
    let (status, listed) = fx.route(Method::GET, "/v1/prompt-operations", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        listed.as_array().is_some_and(|ops| ops.contains(&made)),
        "{listed}"
    );
    let changed = row_op("Triage now", "Triage {row.title}");
    let (status, changed) = fx.route(Method::PUT, &path, Some(to_json(&changed))).await;
    assert_eq!(
        (status, changed["label"].as_str()),
        (StatusCode::OK, Some("Triage now"))
    );
    let calls = format!("{path}/calls");
    let (status, preview) = fx
        .route(
            Method::POST,
            &calls,
            Some(json!({"target": on_t3(), "preview": true})),
        )
        .await;
    assert_eq!(
        (status, preview["records"].as_u64()),
        (StatusCode::OK, Some(1)),
        "{preview}"
    );
    let (status, call) = fx
        .route(Method::POST, &calls, Some(json!({"target": on_t3()})))
        .await;
    assert_eq!(
        (status, call["state"].as_str()),
        (StatusCode::CREATED, Some("started")),
        "{call}"
    );
    let agent = call["agent_id"]
        .as_str()
        .unwrap_or_else(|| panic!("no agent in {call}"));
    let (status, listed) = fx
        .route(
            Method::GET,
            &format!("/v1/operation-calls?agent={agent}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed.as_array().map(Vec::len), Some(1), "{listed}");
    assert_eq!(listed[0]["id"], call["id"]);
    // The catalog holds a person's operation while it is there, and a plugin's.
    let in_catalog = |catalog: &Value, wanted: &str| {
        catalog["operations"]
            .as_array()
            .is_some_and(|ops| ops.iter().any(|o| o["id"] == wanted))
    };
    let (status, catalog) = fx.route(Method::GET, "/v1/catalog", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(in_catalog(&catalog, &id), "{catalog}");
    assert!(in_catalog(&catalog, "tickets:summarize"), "{catalog}");
    assert_eq!(
        fx.route(Method::DELETE, &path, None).await,
        (StatusCode::NO_CONTENT, Value::Null)
    );
    let (_, catalog) = fx.route(Method::GET, "/v1/catalog", None).await;
    assert!(!in_catalog(&catalog, &id), "{catalog}");
    assert!(in_catalog(&catalog, "tickets:summarize"), "{catalog}");
}

/// A request and the answer it must get.
struct Refusal {
    method: Method,
    path: String,
    body: Option<Value>,
    status: StatusCode,
    code: &'static str,
    says: &'static str,
}

fn refusal(
    method: Method,
    path: &str,
    body: Option<Value>,
    status: StatusCode,
    code: &'static str,
    says: &'static str,
) -> Refusal {
    Refusal {
        method,
        path: path.to_owned(),
        body,
        status,
        code,
        says,
    }
}

/// `row_op("A", "{row.title}")` as JSON with `key` set to `value`.
fn op_with(key: &str, value: Value) -> Value {
    let mut body = to_json(&row_op("A", "{row.title}"));
    body[key] = value;
    body
}

/// The refusals of an operation's own routes.
fn operation_refusals() -> Vec<Refusal> {
    use StatusCode as S;
    let post = |body: Value, says: &'static str| {
        refusal(
            Method::POST,
            "/v1/prompt-operations",
            Some(body),
            S::BAD_REQUEST,
            "invalid_operation",
            says,
        )
    };
    let label = "the label must be 1 to 128 characters with no hidden characters";
    let shipped = "a prompt-based operation a plugin ships cannot be changed or deleted";
    vec![
        post(op_with("label", json!("")), label),
        // A label of spaces alone is refused with the same sentence (present behaviour).
        post(op_with("label", json!("   ")), label),
        post(op_with("prompt", json!("")), "the prompt must be 1 to 20000 characters"),
        post(
            op_with("prompt", json!("{count}")),
            "the prompt names {count}, but an operation on one record has no count",
        ),
        post(
            op_with("prompt", json!("{row.nope}")),
            "the prompt names {row.nope}, which is not a built-in member or a field of what the operation applies to",
        ),
        post(
            op_with(
                "applies_to",
                json!({"target": {"by": "resource", "plugin_id": "nope", "resource": "ticket"}, "scope": "row"}),
            ),
            "no such plugin",
        ),
        post(
            op_with("model", json!("model-1")),
            "a model or a thinking level needs a program",
        ),
        post(
            op_with("record_cap", json!({"limit": 0})),
            "a record cap is 1 to 100000",
        ),
        refusal(
            Method::GET,
            "/v1/prompt-operations/nope",
            None,
            S::NOT_FOUND,
            "operation_not_found",
            "no such prompt-based operation",
        ),
        refusal(
            Method::PUT,
            "/v1/prompt-operations/tickets:summarize",
            Some(op_with("label", json!("B"))),
            S::CONFLICT,
            "operation_not_editable",
            shipped,
        ),
        refusal(
            Method::DELETE,
            "/v1/prompt-operations/tickets:summarize",
            None,
            S::CONFLICT,
            "operation_not_editable",
            shipped,
        ),
    ]
}

/// The refusals of a call of the row operation `row_id` or the dataset one
/// `set_id`, of the calls' listing and of the caps.
fn call_refusals(row_id: &str, set_id: &str) -> Vec<Refusal> {
    use StatusCode as S;
    let call = |id: &str, target: Value, status: S, code: &'static str, says: &'static str| {
        refusal(
            Method::POST,
            &format!("/v1/prompt-operations/{id}/calls"),
            Some(json!({ "target": target })),
            status,
            code,
            says,
        )
    };
    let calls = |query: &str, says: &'static str| {
        refusal(
            Method::GET,
            &format!("/v1/operation-calls?{query}"),
            None,
            S::BAD_REQUEST,
            "bad_request",
            says,
        )
    };
    let caps = |body: Value, says: &'static str| {
        refusal(
            Method::PUT,
            "/v1/settings/operation-caps",
            Some(body),
            S::BAD_REQUEST,
            "invalid_caps",
            says,
        )
    };
    let ticket = |ids: Value| json!({"on": "records", "plugin_id": "tickets", "resource": "ticket", "ids": ids});
    vec![
        call(
            row_id,
            ticket(json!(["T1", "T2"])),
            S::BAD_REQUEST,
            "invalid_call",
            "this operation takes one record",
        ),
        call(
            set_id,
            ticket(json!(["T1"])),
            S::BAD_REQUEST,
            "invalid_call",
            "this operation takes the records of a view",
        ),
        call(
            row_id,
            json!({"on": "records", "plugin_id": "desk", "resource": "case", "ids": ["C1"]}),
            S::BAD_REQUEST,
            "invalid_call",
            "this operation does not apply to these records",
        ),
        call(
            row_id,
            ticket(json!(["T9"])),
            S::NOT_FOUND,
            "record_not_found",
            "no such record",
        ),
        call(
            row_id,
            json!({"on": "alert", "alert_id": AlertId::new()}),
            S::NOT_FOUND,
            "alert_not_found",
            "no such alert",
        ),
        call(
            "nope",
            ticket(json!(["T1"])),
            S::NOT_FOUND,
            "operation_not_found",
            "no such prompt-based operation",
        ),
        calls("agent=nope", "invalid agent id"),
        calls("alert=nope", "invalid alert id"),
        calls("limit=many", "limit must be a whole number"),
        calls("monitor=a&monitor=b", "a key of the query is given twice"),
        caps(
            json!({"record_cap": 100_001, "run_cap": 5}),
            "a record cap is 1 to 100000, or null for no limit",
        ),
        caps(
            json!({"record_cap": 5, "run_cap": 1001}),
            "a run cap is 1 to 1000, or null for no limit",
        ),
    ]
}

#[tokio::test]
async fn every_refusal_has_its_status_code_and_sentence() {
    let fx = ops_fixture().await;
    let ops = fx.operations();
    let row = ops
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let set = ops
        .create(dataset_op("Sweep", "{count}"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    for r in operation_refusals()
        .into_iter()
        .chain(call_refusals(&row.id, &set.id))
    {
        let (status, body) = fx.route(r.method.clone(), &r.path, r.body.clone()).await;
        assert_eq!(
            (status, body["error"].as_str(), body["message"].as_str()),
            (r.status, Some(r.code), Some(r.says)),
            "{} {}",
            r.method,
            r.path
        );
    }
    // Not the type, an unknown member: the route's own sentence.
    for body in [json!([1]), op_with("on_alert", json!({}))] {
        let (status, answer) = fx
            .route(Method::POST, "/v1/prompt-operations", Some(body))
            .await;
        assert_eq!(
            (status, answer["error"].as_str(), answer["message"].as_str()),
            (
                StatusCode::BAD_REQUEST,
                Some("invalid_operation"),
                Some(NOT_AN_OPERATION)
            ),
            "{answer}"
        );
    }
    // No repository at all.
    let bare = ops_fixture_without_repos().await;
    let op = bare
        .operations()
        .create(row_op("Plain", "{row.title}"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let target =
        json!({"on": "records", "plugin_id": "tickets", "resource": "ticket", "ids": ["T1"]});
    let (status, body) = bare
        .route(
            Method::POST,
            &format!("/v1/prompt-operations/{}/calls", op.id),
            Some(json!({ "target": target })),
        )
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::CONFLICT, Some("no_repository"))
    );
}

/// What a body that is not JSON is answered with, on every route.
const NOT_JSON: (StatusCode, &str, &str) = (
    StatusCode::BAD_REQUEST,
    "bad_request",
    "the body is not JSON",
);

/// What a body that is not an operation is answered with.
const NOT_AN_OPERATION: &str = "the body is not a prompt-based operation: it has a key an \
                                operation does not take, or lacks or mistypes one it needs";

#[tokio::test]
async fn a_body_a_route_cannot_read_is_answered_with_a_fixed_sentence() {
    let fx = ops_fixture().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let one = format!("/v1/prompt-operations/{}", row.id);
    let calls = format!("{one}/calls");
    let caps = "/v1/settings/operation-caps";
    let refused = |code: &'static str, says: &'static str| (StatusCode::BAD_REQUEST, code, says);
    let operation = refused("invalid_operation", NOT_AN_OPERATION);
    let call = refused(
        "invalid_call",
        "the body is not a call of an operation: it has a key a call does not take, \
         or lacks or mistypes one it needs",
    );
    let caps_body = refused(
        "invalid_caps",
        "the body is not the caps' defaults: both record_cap and run_cap are needed, \
         each a number or null",
    );
    // A value the parser would quote back, in a member it reads.
    let marker = "Marker-5e2a";
    let ops = "/v1/prompt-operations";
    let not_json = "{not json".to_owned();
    let mistyped = op_with("outcome", json!(marker)).to_string();
    let unknown = op_with("on_alert", json!({})).to_string();
    let no_target = json!({"target": {"on": marker}}).to_string();
    let extra = json!({"target": on_t3(), "after": 1}).to_string();
    let bad_cap = json!({"record_cap": marker, "run_cap": 5}).to_string();
    let one_cap = json!({"record_cap": 5}).to_string();
    let cases = [
        (Method::POST, ops, &not_json, NOT_JSON),
        (Method::POST, ops, &mistyped, operation),
        (Method::POST, ops, &unknown, operation),
        (Method::PUT, one.as_str(), &not_json, NOT_JSON),
        (Method::PUT, one.as_str(), &mistyped, operation),
        (Method::POST, calls.as_str(), &not_json, NOT_JSON),
        (Method::POST, calls.as_str(), &no_target, call),
        (Method::POST, calls.as_str(), &extra, call),
        (Method::PUT, caps, &not_json, NOT_JSON),
        (Method::PUT, caps, &bad_cap, caps_body),
        (Method::PUT, caps, &one_cap, caps_body),
    ];
    for (method, path, body, (status, code, says)) in cases {
        let (got, answer) = fx.route_text(method.clone(), path, body).await;
        assert_eq!(
            (got, answer["error"].as_str(), answer["message"].as_str()),
            (status, Some(code), Some(says)),
            "{method} {path} {body}"
        );
    }
    // Nothing was made or changed by them.
    let (_, listed) = fx.route(Method::GET, "/v1/prompt-operations", None).await;
    assert!(!listed.to_string().contains(marker), "{listed}");
    assert!(fx.harness.requests().is_empty());
}

// A prompt is bounded in characters: 20,000 of four bytes each fit an operation's body, made and
// replaced; a body past the routes' limit is refused by both.
#[tokio::test]
async fn an_operation_s_body_holds_a_prompt_of_20000_four_byte_characters() {
    let fx = ops_fixture().await;
    let value = "{row.title}";
    let prompt = format!("{}{value}", "\u{20000}".repeat(20_000 - value.len()));
    assert_eq!((prompt.chars().count(), prompt.len()), (20_000, 79_967));
    let body = op_with("prompt", json!(prompt));
    let ops = "/v1/prompt-operations";
    let (status, made) = fx.route(Method::POST, ops, Some(body.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let one = format!("{ops}/{}", id_of(&made));
    let (status, replaced) = fx.route(Method::PUT, &one, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{replaced}");
    let big = op_with("prompt", json!("x".repeat(130 * 1024)));
    for (method, path) in [(Method::POST, ops), (Method::PUT, one.as_str())] {
        let (status, _) = fx.route(method.clone(), path, Some(big.clone())).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{method} {path}");
    }
}

#[tokio::test]
async fn the_caps_defaults_are_read_and_replaced() {
    let fx = ops_fixture().await;
    let path = "/v1/settings/operation-caps";
    assert_eq!(
        fx.route(Method::GET, path, None).await,
        (StatusCode::OK, json!({"record_cap": 2000, "run_cap": 5}))
    );
    let (status, caps) = fx
        .route(
            Method::PUT,
            path,
            Some(json!({"record_cap": null, "run_cap": 0})),
        )
        .await;
    assert_eq!(
        (status, caps),
        (StatusCode::OK, json!({"record_cap": null, "run_cap": null}))
    );
    assert_eq!(
        fx.route(Method::GET, path, None).await,
        (StatusCode::OK, json!({"record_cap": null, "run_cap": null}))
    );
    let (status, caps) = fx
        .route(
            Method::PUT,
            path,
            Some(json!({"record_cap": 100_000, "run_cap": 1000})),
        )
        .await;
    assert_eq!(
        (status, caps),
        (
            StatusCode::OK,
            json!({"record_cap": 100_000, "run_cap": 1000})
        )
    );
    let (status, body) = fx
        .route(
            Method::PUT,
            path,
            Some(json!({"record_cap": 100_001, "run_cap": 5})),
        )
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid_caps"))
    );
    // A refused change leaves the caps as they were.
    assert_eq!(
        fx.route(Method::GET, path, None).await,
        (
            StatusCode::OK,
            json!({"record_cap": 100_000, "run_cap": 1000})
        )
    );
}

#[tokio::test]
async fn no_log_line_holds_a_prompt_a_value_a_path_or_a_label() {
    let logs = common::logs::logs();
    let fx = ops_fixture_with_programs().await;
    // A re-synced page with T3 under this title.
    fx.retitle("T3", "Title-0b77").await;
    let row = NewPromptOperation {
        program: Some(AgentProgram::ClaudeCode),
        model: Some("model-5d1e".into()),
        ..row_op("Label-7f3a", "Prompt-91c2 {row.title}")
    };
    let post = |body: Value| fx.route(Method::POST, "/v1/prompt-operations", Some(body));
    let (status, row) = post(to_json(&row)).await;
    assert_eq!(status, StatusCode::CREATED, "{row}");
    let set = dataset_op("Label-2c4d", "Prompt-77aa {count}");
    let (status, set) = post(to_json(&set)).await;
    assert_eq!(status, StatusCode::CREATED, "{set}");
    let row_calls = format!("/v1/prompt-operations/{}/calls", id_of(&row));
    let (status, _) = fx
        .route(Method::POST, &row_calls, Some(json!({"target": on_t3()})))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let set_calls = format!("/v1/prompt-operations/{}/calls", id_of(&set));
    let (status, set_call) = fx
        .route(Method::POST, &set_calls, Some(to_json(&view_call(false))))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{set_call}");
    // What must stay out of the log was there: the title in the message, the records file on
    // disk.
    let requests = wait_for_requests(&fx.harness, 2).await;
    assert!(requests.iter().any(|r| r.prompt.contains("Title-0b77")));
    let file = fx
        .home()
        .join("operations")
        .join(id_of(&set_call))
        .join("records.jsonl");
    assert!(file.is_file());
    fx.programs()
        .set_hold(AgentProgram::ClaudeCode, HoldReason::Refused, None, None)
        .await
        .unwrap_or_else(|e| panic!("the hold was not set: {e}"));
    let (status, refused) = fx
        .route(Method::POST, &row_calls, Some(json!({"target": on_t3()})))
        .await;
    assert_eq!(
        (status, refused["error"].as_str()),
        (StatusCode::CONFLICT, Some("program_held"))
    );
    let (status, _) = fx.route(Method::GET, "/v1/operation-calls", None).await;
    assert_eq!(status, StatusCode::OK);
    let text = logs.text();
    let home = fx.home();
    let home = home
        .to_str()
        .unwrap_or_else(|| panic!("the home is not text"));
    for secret in [
        "Label-7f3a",
        "Label-2c4d",
        "Prompt-91c2",
        "Prompt-77aa",
        "model-5d1e",
        "Title-0b77",
        "records.jsonl",
        home,
    ] {
        assert!(!text.contains(secret), "{secret}");
    }
    assert!(text.contains("a prompt-based operation was called"));
}

/// The note of a `chat` operation whose automatic run could start its agent
/// only in a folder of this computer.
const PLACE_NOTE: &str = "an automatic run of this operation will not run: it starts an agent \
                          only in a container, or in a sandbox as a worktree agent";

/// How many `monitor_updated` events of monitor `id` the fixture's bus carried.
fn updates_of(fx: &operations_support::OpsFx, id: &str) -> usize {
    fx.published()
        .iter()
        .filter(|e| matches!(&e.kind, EventKind::MonitorUpdated(m) if m.id == id))
        .count()
}

#[tokio::test]
async fn a_monitor_s_operation_is_set_read_and_taken_off() {
    let fx = ops_fixture().await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let path = format!("/v1/monitors/{monitor}/on-alert");
    let none = (StatusCode::OK, Value::Null);
    assert_eq!(fx.route(Method::GET, &path, None).await, none);
    let body = json!({"operation_id": row.id, "run_cap": {"limit": 2}});
    let before = updates_of(&fx, &monitor);
    let (status, set) = fx.route(Method::PUT, &path, Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(set["monitor_id"].as_str(), Some(monitor.as_str()));
    assert_eq!(set["on_alert"]["run_cap"], json!({"limit": 2}));
    assert_eq!(set["runs_last_day"].as_u64(), Some(0));
    assert!(updates_of(&fx, &monitor) > before, "no monitor_updated");
    // The fixture's new agents are worktree agents with no sandbox: a `chat` operation says it.
    assert_eq!(set["note"], json!(PLACE_NOTE));
    let intent_op = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..row_op("Plan", "{row.title}")
        })
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let as_intent = fx
        .operations()
        .set_follow_up(
            &monitor,
            OnAlert {
                operation_id: intent_op.id,
                run_cap: CapSetting::Default,
            },
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    // An intent's polish runs read-only in the repository.
    assert_eq!(as_intent.note, None);
    let (status, _) = fx.route(Method::PUT, &path, Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    // The app's edit of the monitor (a `PUT` with every member of `NewMonitor`) keeps it.
    let edit = fx.monitor_body(&monitor).await;
    let (status, edited) = fx
        .route(Method::PUT, &format!("/v1/monitors/{monitor}"), Some(edit))
        .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    let (status, read) = fx.route(Method::GET, &path, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(read["on_alert"]["operation_id"], json!(row.id));
    assert_eq!(read["note"], json!(PLACE_NOTE));
    // A follow-up whose monitor is gone is not listed.
    fx.state
        .store
        .set_follow_up(
            "no-such-monitor",
            &OnAlert {
                operation_id: row.id.clone(),
                run_cap: CapSetting::Default,
            },
            chrono::Utc::now(),
        )
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let (status, all) = fx.route(Method::GET, "/v1/monitor-follow-ups", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(all, json!([read]));
    let before = updates_of(&fx, &monitor);
    let (status, _) = fx.route(Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(updates_of(&fx, &monitor) > before, "no monitor_updated");
    assert_eq!(fx.route(Method::GET, &path, None).await, none);
    // None set is not an error.
    assert_eq!(
        fx.route(Method::DELETE, &path, None).await.0,
        StatusCode::NO_CONTENT
    );
}

/// The code of a monitor's operation refused.
const INVALID: &str = "invalid_on_alert";

#[tokio::test]
async fn a_monitor_s_operation_must_apply_to_what_it_watches() {
    let fx = ops_fixture().await;
    let each = fx.each_monitor_on_open_tickets().await;
    let count = fx.count_monitor_on_open_tickets().await;
    let ops = fx.operations();
    let made = |new: NewPromptOperation| {
        let ops = ops.clone();
        async move { ops.create(new).await.unwrap_or_else(|e| panic!("{e}")).id }
    };
    let dataset = made(dataset_op("Sweep", "{count}")).await;
    let row = made(row_op("Triage", "{row.title}")).await;
    let selection = made(selection_op("Pick", "{count}")).await;
    // Another plugin's resource.
    let desk_row = made(desk_row_op()).await;
    let nope = "nope".to_owned();
    let one = "an each monitor runs an operation on one record";
    let view = "a count monitor runs an operation on the records of a view";
    let elsewhere = "this operation does not apply to what this monitor watches";
    for (monitor, op, says) in [
        (&each, &dataset, one),
        (&each, &selection, one),
        (&count, &row, view),
        (&count, &selection, view),
        (&each, &desk_row, elsewhere),
        (&each, &nope, "no such prompt-based operation"),
    ] {
        let (status, body) = fx
            .route(
                Method::PUT,
                &format!("/v1/monitors/{monitor}/on-alert"),
                Some(json!({"operation_id": op})),
            )
            .await;
        let refused = (StatusCode::BAD_REQUEST, Some(INVALID), Some(says));
        assert_eq!(
            (status, body["error"].as_str(), body["message"].as_str()),
            refused,
            "{op}"
        );
    }
    let path = format!("/v1/monitors/{each}/on-alert");
    let cap = |n: u32| json!({"operation_id": row, "run_cap": {"limit": n}}).to_string();
    let refused = |code: &'static str, says: &'static str| (StatusCode::BAD_REQUEST, code, says);
    let run_cap = refused("invalid_on_alert", "a run cap is 1 to 1000");
    let not_one = refused(
        "invalid_on_alert",
        "the body is not a monitor's operation: it has a key one does not take, \
         or lacks or mistypes one it needs",
    );
    let not_json = refused("bad_request", "the body is not JSON");
    let extra = json!({"operation_id": row, "level": "Marker-3d1f"}).to_string();
    let mistyped = json!({"operation_id": row, "run_cap": "Marker-3d1f"}).to_string();
    for (body, (status, code, says)) in [
        (cap(0), run_cap),
        (cap(1001), run_cap),
        ("{not json".to_owned(), not_json),
        (extra, not_one),
        (mistyped, not_one),
    ] {
        let (got, answer) = fx.route_text(Method::PUT, &path, &body).await;
        assert_eq!(
            (got, answer["error"].as_str(), answer["message"].as_str()),
            (status, Some(code), Some(says)),
            "{body}"
        );
    }
    // A monitor there is not.
    for method in [Method::GET, Method::PUT, Method::DELETE] {
        let body = (method == Method::PUT).then(|| json!({"operation_id": row}));
        let (status, answer) = fx
            .route(method.clone(), "/v1/monitors/no-such/on-alert", body)
            .await;
        assert_eq!(
            (status, answer["error"].as_str()),
            (StatusCode::NOT_FOUND, Some("monitor_not_found")),
            "{method}"
        );
    }
    // Nothing was set, and the edges of the run cap are taken.
    let (_, all) = fx.route(Method::GET, "/v1/monitor-follow-ups", None).await;
    assert_eq!(all, json!([]));
    for n in [1, 1000] {
        let (status, set) = fx.route_text(Method::PUT, &path, &cap(n)).await;
        assert_eq!(status, StatusCode::OK, "{set}");
    }
}

#[tokio::test]
async fn a_new_monitor_with_on_alert_is_still_refused() {
    let fx = ops_fixture().await;
    let mut body = fx.each_monitor_body();
    body["on_alert"] = json!({"operation_id": "x"});
    let (status, _) = fx.route(Method::POST, "/v1/monitors", Some(body)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

// Pins present behaviour: three refusals the service's tests reach, answered through the routes.
#[tokio::test]
async fn an_operation_in_use_past_the_limit_or_whose_repository_is_gone_is_a_conflict() {
    let fx = ops_fixture().await;
    let said = |(status, body): (StatusCode, Value)| {
        let text = |key: &str| body[key].as_str().map(str::to_owned);
        (status, text("error"), text("message"))
    };
    let conflict = |code: &str, says: &str| {
        (
            StatusCode::CONFLICT,
            Some(code.to_owned()),
            Some(says.to_owned()),
        )
    };
    // A monitor runs it: it is neither deleted nor applied to something else.
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let on_alert = json!({"operation_id": row.id, "run_cap": "default"});
    let path = format!("/v1/monitors/{monitor}/on-alert");
    let (status, set) = fx.route(Method::PUT, &path, Some(on_alert)).await;
    assert_eq!(status, StatusCode::OK, "{set}");
    let one = format!("/v1/prompt-operations/{}", row.id);
    let in_use = conflict(
        "operation_in_use",
        "a monitor runs this operation when it alerts: take it off that monitor first",
    );
    assert_eq!(said(fx.route(Method::DELETE, &one, None).await), in_use);
    let retargeted = to_json(&dataset_op("Triage", "{count}"));
    assert_eq!(
        said(fx.route(Method::PUT, &one, Some(retargeted)).await),
        in_use
    );
    // The two hundred and first.
    for i in 1..200 {
        fx.operations()
            .create(row_op(&format!("op {i}"), "{row.title}"))
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let more = to_json(&row_op("One more", "{row.title}"));
    assert_eq!(
        said(
            fx.route(Method::POST, "/v1/prompt-operations", Some(more))
                .await
        ),
        conflict(
            "operation_limit",
            "this daemon already has 200 prompt-based operations"
        )
    );
    // No route removes a repository: a stored operation naming one not added stands in.
    let stale = NewPromptOperation {
        repository: Some(RepoId::new()),
        ..row_op("Stale", "{row.title}")
    };
    fx.state
        .store
        .insert_user_operation("stale", &stale, Utc::now())
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let preview = json!({"target": on_t3(), "preview": true});
    assert_eq!(
        said(
            fx.route(
                Method::POST,
                "/v1/prompt-operations/stale/calls",
                Some(preview)
            )
            .await
        ),
        conflict(
            "operation_repository_gone",
            "the repository this operation names is no longer added to this daemon"
        )
    );
}

/// The fixture over a store in a file, and a second pool on that file.
async fn fixture_on_a_file() -> (tempfile::TempDir, operations_support::OpsFx, SqlitePool) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"));
    let db = dir.path().join("smithagents.db");
    let store = Store::open(&db)
        .await
        .unwrap_or_else(|e| panic!("the store did not open: {e}"));
    let raw = SqlitePool::connect_with(SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap_or_else(|e| panic!("the second pool did not open: {e}"));
    (dir, ops_fixture_on(store).await, raw)
}

#[tokio::test]
async fn a_follow_up_that_cannot_be_read_is_never_written_over() {
    let (_dir, fx, raw) = fixture_on_a_file().await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let path = format!("/v1/monitors/{monitor}/on-alert");
    let body = json!({"operation_id": row.id});
    assert_eq!(
        fx.route(Method::PUT, &path, Some(body.clone())).await.0,
        StatusCode::OK
    );
    sqlx::query("UPDATE monitor_follow_ups SET run_cap_json = 'Marker-61be' WHERE monitor_id = ?")
        .bind(&monitor)
        .execute(&raw)
        .await
        .unwrap_or_else(|e| panic!("the row was not broken: {e}"));
    let internal = (
        StatusCode::INTERNAL_SERVER_ERROR,
        Some("internal"),
        Some("internal error"),
    );
    for (method, body) in [(Method::PUT, Some(body)), (Method::GET, None)] {
        let (status, answer) = fx.route(method, &path, body).await;
        assert_eq!(
            (status, answer["error"].as_str(), answer["message"].as_str()),
            internal
        );
    }
    let (kept,): (String,) =
        sqlx::query_as("SELECT run_cap_json FROM monitor_follow_ups WHERE monitor_id = ?")
            .bind(&monitor)
            .fetch_one(&raw)
            .await
            .unwrap_or_else(|e| panic!("the row did not read: {e}"));
    assert_eq!(kept, "Marker-61be");
    // Left out of the list; taken off by a person.
    let (status, all) = fx.route(Method::GET, "/v1/monitor-follow-ups", None).await;
    assert_eq!((status, all), (StatusCode::OK, json!([])));
    assert_eq!(
        fx.route(Method::DELETE, &path, None).await.0,
        StatusCode::NO_CONTENT
    );
    let none = (StatusCode::OK, Value::Null);
    assert_eq!(fx.route(Method::GET, &path, None).await, none);
}

#[tokio::test]
async fn a_follow_up_whose_operation_cannot_be_read_is_left_out_of_the_list() {
    let logs = common::logs::logs();
    let (_dir, fx, raw) = fixture_on_a_file().await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let path = format!("/v1/monitors/{monitor}/on-alert");
    let set = fx
        .route(Method::PUT, &path, Some(json!({"operation_id": row.id})))
        .await;
    assert_eq!(set.0, StatusCode::OK);
    sqlx::query("UPDATE prompt_operations SET spec_json = '{not json' WHERE id = ?")
        .bind(&row.id)
        .execute(&raw)
        .await
        .unwrap_or_else(|e| panic!("the row was not broken: {e}"));
    // Listed twice, warned about once while the store is open.
    for _ in 0..2 {
        let (status, all) = fx.route(Method::GET, "/v1/monitor-follow-ups", None).await;
        assert_eq!((status, all), (StatusCode::OK, json!([])));
    }
    let said = logs.lines_with(&["so its follow-up is left out", &monitor]);
    assert_eq!(said.len(), 1, "{said:?}");
    let (status, one) = fx.route(Method::GET, &path, None).await;
    assert_eq!(
        (status, one["message"].as_str()),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Some("a stored prompt-based operation cannot be read")
        )
    );
}

#[tokio::test]
async fn a_follow_up_whose_repository_cannot_be_read_is_left_out_with_its_own_warning() {
    let logs = common::logs::logs();
    let (_dir, fx, raw) = fixture_on_a_file().await;
    // New agents in containers: the note reads the repository the operation names.
    let defaults = AgentDefaults {
        isolation: IsolationSettings {
            default: Isolation::Container,
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    };
    fx.state
        .store
        .set_setting("agent_defaults", &defaults)
        .await
        .unwrap_or_else(|e| panic!("the defaults were not saved: {e}"));
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(NewPromptOperation {
            repository: Some(fx.repo.id),
            ..row_op("Triage", "{row.title}")
        })
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let path = format!("/v1/monitors/{monitor}/on-alert");
    let (status, set) = fx
        .route(Method::PUT, &path, Some(json!({"operation_id": row.id})))
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    // Bound, so the statement's own log line does not hold it.
    sqlx::query("UPDATE repos SET created_at = ? WHERE id = ?")
        .bind("Marker-5e0c")
        .bind(fx.repo.id.to_string())
        .execute(&raw)
        .await
        .unwrap_or_else(|e| panic!("the row was not broken: {e}"));
    let (status, all) = fx.route(Method::GET, "/v1/monitor-follow-ups", None).await;
    assert_eq!((status, all), (StatusCode::OK, json!([])));
    let said = logs.lines_with(&[
        "the repository a monitor's operation names cannot be read, so its follow-up is left out",
        &monitor,
    ]);
    assert_eq!(said.len(), 1, "{said:?}");
    let operation_s = logs.lines_with(&["a monitor's operation cannot be read", &monitor]);
    assert!(operation_s.is_empty(), "{operation_s:?}");
    let marked = logs.lines_with(&["Marker-5e0c"]);
    assert!(marked.is_empty(), "{marked:?}");
}

#[tokio::test]
async fn a_monitor_not_read_again_once_its_operation_is_taken_off_is_logged_by_class() {
    let logs = common::logs::logs();
    let (_dir, fx, raw) = fixture_on_a_file().await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let path = format!("/v1/monitors/{monitor}/on-alert");
    let (status, set) = fx
        .route(Method::PUT, &path, Some(json!({"operation_id": row.id})))
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    // Taking the follow-up off leaves its monitor's row unreadable, between the two reads.
    sqlx::query(
        "CREATE TRIGGER broken_after_removal AFTER DELETE ON monitor_follow_ups BEGIN \
         UPDATE monitors SET spec_json = '{not json' WHERE id = OLD.monitor_id; END",
    )
    .execute(&raw)
    .await
    .unwrap_or_else(|e| panic!("the trigger was not made: {e}"));
    let (status, _) = fx.route(Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(fx
        .state
        .store
        .follow_up(&monitor)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
        .is_none());
    let said = logs.lines_with(&["could not be read again", &monitor]);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("monitor_not_found"), "{said:?}");
    // A monitor deleted in between is no fault: said at debug, not warned.
    assert!(said[0].contains("DEBUG"), "{said:?}");
}

#[tokio::test]
async fn a_monitor_that_cannot_be_read_is_given_no_operation() {
    let (_dir, fx, raw) = fixture_on_a_file().await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let row = fx
        .operations()
        .create(row_op("Triage", "{row.title}"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    sqlx::query("UPDATE monitors SET spec_json = '{not json' WHERE id = ?")
        .bind(&monitor)
        .execute(&raw)
        .await
        .unwrap_or_else(|e| panic!("the row was not broken: {e}"));
    let (status, answer) = fx
        .route(
            Method::PUT,
            &format!("/v1/monitors/{monitor}/on-alert"),
            Some(json!({"operation_id": row.id})),
        )
        .await;
    assert_eq!(
        (status, answer["error"].as_str()),
        (StatusCode::NOT_FOUND, Some("monitor_not_found"))
    );
    assert!(fx
        .state
        .store
        .follow_up(&monitor)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
        .is_none());
}

#[tokio::test]
async fn this_daemon_s_automatic_runs_make_intents() {
    // The routes' service is the daemon's own, and so is the one the alerts' runs are made
    // through: each as `OperationService::new` makes it, automatic intents on. T1 open; the
    // program service finds the fixture's `claude` stand-in.
    let fx = ops_fixture_with_follow_ups_sandboxed(2).await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let plan = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..row_op("Plan", "{row.title}")
        })
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let path = format!("/v1/monitors/{monitor}/on-alert");
    let body = json!({"operation_id": plan.id, "run_cap": "default"});
    let (status, set) = fx.route(Method::PUT, &path, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(set["note"], Value::Null);
    let (status, all) = fx.route(Method::GET, "/v1/monitor-follow-ups", None).await;
    assert_eq!(status, StatusCode::OK, "{all}");
    assert_eq!(all[0]["note"], Value::Null);
    fx.monitors()
        .evaluate_one(&monitor)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let calls = wait_until_settled(&fx, &monitor, 1).await;
    assert_eq!(calls[0].state, CallState::Started, "{calls:?}");
    assert!(calls[0].intent_id.is_some(), "{calls:?}");
}

/// The note of `monitor`'s follow-up once it names operation `op`.
async fn note_of(fx: &operations_support::OpsFx, monitor: &str, op: String) -> Option<String> {
    let on = OnAlert {
        operation_id: op,
        run_cap: CapSetting::Default,
    };
    fx.operations()
        .set_follow_up(monitor, on)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
        .note
}

#[tokio::test]
async fn a_follow_up_s_note_says_why_an_automatic_run_will_not_run() {
    // New agents in containers: a `chat` operation's automatic run may start one.
    let mut fx = ops_fixture_with_containers().await;
    let monitor = fx.each_monitor_on_open_tickets().await;
    let chat = fx
        .operations()
        .create(NewPromptOperation {
            repository: Some(fx.repo.id),
            ..row_op("Triage", "{row.title}")
        })
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(note_of(&fx, &monitor, chat.id.clone()).await, None);
    let intent = fx
        .operations()
        .create(NewPromptOperation {
            outcome: OperationOutcome::Intent,
            ..row_op("Plan", "{row.title}")
        })
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(note_of(&fx, &monitor, intent.id.clone()).await, None);

    // A repository with no source control gets an agent in its folder, whatever the defaults.
    let notes = fx.tmp.path().join("notes");
    std::fs::create_dir_all(&notes).unwrap_or_else(|e| panic!("no plain folder: {e}"));
    let plain = fx
        .state
        .service
        .add_repo(&notes, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("the folder was not added: {e}"));
    let in_its_folder = fx
        .operations()
        .create(NewPromptOperation {
            repository: Some(plain.id),
            ..row_op("Sort", "{row.title}")
        })
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        note_of(&fx, &monitor, in_its_folder.id).await.as_deref(),
        Some(
            "an automatic run of this operation will not run: it starts an agent only in a \
             container, or in a sandbox as a worktree agent"
        )
    );

    fx.automatic_intents = false;
    assert_eq!(
        note_of(&fx, &monitor, intent.id).await.as_deref(),
        Some(
            "an automatic run of this operation will not run: on this daemon it makes no intent \
             by itself; run it by hand from the alert's row"
        )
    );
    assert_eq!(note_of(&fx, &monitor, chat.id).await, None);

    // The monitor edited to count its records: a row's operation no longer applies to it.
    fx.monitors()
        .update(&monitor, ticket_monitor(MonitorKind::Count))
        .await
        .unwrap_or_else(|e| panic!("the monitor was not edited: {e}"));
    let path = format!("/v1/monitors/{monitor}/on-alert");
    let (status, read) = fx.route(Method::GET, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(
        read["note"],
        json!("the operation no longer applies to what this monitor watches")
    );

    // A plugin's operation whose plugin is turned off no longer exists.
    let count = fx.count_monitor_on_open_tickets().await;
    let path = format!("/v1/monitors/{count}/on-alert");
    let (status, set) = fx
        .route(
            Method::PUT,
            &path,
            Some(json!({"operation_id": "tickets:summarize"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(set["note"], Value::Null);
    let (status, _) = fx
        .route(Method::POST, "/v1/plugins/tickets/disable", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (_, read) = fx.route(Method::GET, &path, None).await;
    assert_eq!(
        read["note"],
        json!("the operation this monitor names no longer exists")
    );
}
