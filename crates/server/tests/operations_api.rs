//! The routes of prompt-based operations, their calls and the caps'
//! defaults, over the operations' shared fixture (`common/operations.rs`):
//! each answer's status, and each refusal's code and fixed sentence.

mod common;
#[path = "common/operations.rs"]
mod operations_support;

use axum::http::{Method, StatusCode};
use operations_support::{
    dataset_op, ops_fixture, ops_fixture_with_programs, ops_fixture_without_repos, row_op,
    view_call, wait_for_requests,
};
use serde_json::{json, Value};
use smithagents_core::agent::AgentProgram;
use smithagents_core::ids::AlertId;
use smithagents_core::program::HoldReason;
use smithagents_core::prompt_operation::NewPromptOperation;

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
    // Past the body limit: the shared extractor's answer. Not the type, an unknown member: the
    // route's own sentence.
    let big = op_with("prompt", json!("x".repeat(70 * 1024)));
    assert_eq!(
        fx.route(Method::POST, "/v1/prompt-operations", Some(big))
            .await
            .0,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    for body in [json!([1]), op_with("on_alert", json!({}))] {
        let (status, answer) = fx
            .route(Method::POST, "/v1/prompt-operations", Some(body))
            .await;
        assert_eq!(
            (status, answer["error"].as_str()),
            (StatusCode::BAD_REQUEST, Some("invalid_operation")),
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
    let operation = refused(
        "invalid_operation",
        "the body is not a prompt-based operation: it has a key an operation does not take, \
         or lacks or mistypes one it needs",
    );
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
