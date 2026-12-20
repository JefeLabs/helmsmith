//! The flows' routes over a scratch META: listed, read, saved, deleted and
//! fetched through the daemon's router, with their refusals' bodies.

#[path = "common/flows.rs"]
mod flows_support;

use axum::http::Method;
use flows_support::*;
use helmsmith_kernel::test_log::Log;
use helmsmith_protocol::daemon::ErrorBody;
use helmsmith_protocol::flow::{
    DeleteFlowRequest, FlowErrorBody, FlowList, FlowRecord, SaveFlowRequest,
};
use serde_json::json;

#[tokio::test]
async fn the_routes_list_read_save_and_delete() {
    isolate_git_config();
    let meta = Meta::new().await;
    let app = app(&meta).await;
    let (status, saved) = call(
        &app,
        Method::PUT,
        "/v1/flows/a",
        Some(json!({"flow": demo("a"), "base_revision": null})),
    )
    .await;
    assert_eq!(
        (status, saved["where"].as_str(), saved["branch"].as_str()),
        (200, Some("branch"), Some("flows/a"))
    );
    let (status, list) = call(&app, Method::GET, "/v1/flows", None).await;
    assert_eq!(
        (
            status,
            list["kept"].as_str(),
            list["flows"][0]["id"].as_str()
        ),
        (200, Some("meta"), Some("a"))
    );
    let (status, record) = call(&app, Method::GET, "/v1/flows/a", None).await;
    assert_eq!((status, &record["flow"]), (200, &demo("a")));
    let (status, _) = call(
        &app,
        Method::DELETE,
        "/v1/flows/a",
        Some(json!({"base_revision": saved["revision"]})),
    )
    .await;
    assert_eq!(status, 204);
    let (status, body) = call(&app, Method::GET, "/v1/flows/a", None).await;
    assert_eq!(
        (status, body),
        (
            404,
            json!({"error": "flow_not_found", "message": "No flow a is kept here."})
        )
    );
}

#[tokio::test]
async fn an_invalid_flow_answers_its_problem_in_the_body() {
    isolate_git_config();
    let meta = Meta::new().await;
    let app = app(&meta).await;
    let mut broken = demo("a");
    broken["edges"][0]["to"] = json!("missing");
    let (status, body) = call(
        &app,
        Method::PUT,
        "/v1/flows/a",
        Some(json!({"flow": broken, "base_revision": null})),
    )
    .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (400, Some("invalid_flow"))
    );
    assert_eq!(body["message"], body["problem"]["message"]);
    assert!(body["problem"]["path"]
        .as_str()
        .unwrap()
        .starts_with("flows[0]"));
    assert!(serde_json::from_value::<ErrorBody>(body).is_ok()); // older clients read it as before
    let (status, body) = call(
        &app,
        Method::PUT,
        "/v1/flows/Bad_Id",
        Some(json!({"flow": demo("a"), "base_revision": null})),
    )
    .await;
    assert_eq!(
        (status, body["error"].as_str(), body.get("problem")),
        (400, Some("invalid_flow_id"), None)
    );
    let (status, body) = call(
        &app,
        Method::PUT,
        "/v1/flows/a",
        Some(json!({"flow": demo("a"), "base_revision": "0".repeat(40)})),
    )
    .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (409, Some("flow_changed"))
    );
    let (status, body) = call(
        &app,
        Method::PUT,
        "/v1/flows/a",
        Some(json!({"flow": demo("a"), "extra": 1})),
    )
    .await;
    assert_eq!((status, body["error"].as_str()), (400, Some("bad_request")));
}

#[tokio::test]
async fn replace_saves_over_a_flow_that_is_not_valid() {
    isolate_git_config();
    let meta = Meta::new().await;
    let main = meta.commit("main", &[("flows/a.flow.json", Some("{"))], "not JSON");
    let app = app(&meta).await;
    let (status, body) = call(
        &app,
        Method::PUT,
        "/v1/flows/a",
        Some(json!({"flow": demo("a"), "base_revision": main})),
    )
    .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (409, Some("flow_replace_needed"))
    );
    let (status, body) = call(
        &app,
        Method::PUT,
        "/v1/flows/a",
        Some(json!({"flow": demo("a"), "base_revision": main, "replace": true})),
    )
    .await;
    assert_eq!((status, body["where"].as_str()), (200, Some("branch")));
}

#[tokio::test]
async fn a_flow_named_fetch_is_read_saved_and_deleted() {
    isolate_git_config();
    let meta = Meta::with_origin().await;
    let app = app(&meta).await;
    let (status, saved) = call(
        &app,
        Method::PUT,
        "/v1/flows/fetch",
        Some(json!({"flow": demo("fetch"), "base_revision": null})),
    )
    .await;
    assert_eq!(status, 200);
    let (status, record) = call(&app, Method::GET, "/v1/flows/fetch", None).await;
    assert_eq!((status, &record["flow"]), (200, &demo("fetch")));
    let (status, list) = call(&app, Method::POST, "/v1/flows/fetch", None).await;
    assert_eq!((status, list["kept"].as_str()), (200, Some("meta"))); // it still fetches
    let (status, _) = call(
        &app,
        Method::DELETE,
        "/v1/flows/fetch",
        Some(json!({"base_revision": saved["revision"]})),
    )
    .await;
    assert_eq!(status, 204);
}

#[tokio::test]
async fn without_the_service_the_routes_answer_unavailable() {
    let home = tempfile::tempdir().unwrap();
    let app = app_without_flows(home.path()).await;
    for (method, path) in [
        (Method::GET, "/v1/flows"),
        (Method::POST, "/v1/flows/fetch"),
        (Method::GET, "/v1/flows/a"),
        (Method::PUT, "/v1/flows/a"),
        (Method::DELETE, "/v1/flows/a"),
    ] {
        let body = (method == Method::PUT)
            .then(|| json!({"flow": demo("a"), "base_revision": null}))
            .or_else(|| {
                (method == Method::DELETE).then(|| json!({"base_revision": "0".repeat(40)}))
            });
        let (status, body) = call(&app, method.clone(), path, body).await;
        assert_eq!(
            (status, body),
            (
                503,
                json!({"error": "flows_unavailable",
                                                "message": "Flows are not available on this runtime."})
            ),
            "{method} {path}"
        );
    }
}

#[tokio::test]
async fn a_git_failure_is_logged_once_at_error_without_git_s_words() {
    isolate_git_config();
    let meta = Meta::new().await;
    meta.commit(
        "main",
        &[("flows/a.flow.json", Some(&pretty(&demo("a"))))],
        "a",
    );
    // An outer repository around META that holds a flow a of its own.
    scratch_git(meta.dir.path(), &["init", "-q", "-b", "main"]);
    std::fs::create_dir(meta.dir.path().join("flows")).unwrap();
    std::fs::write(
        meta.dir.path().join("flows/a.flow.json"),
        pretty(&demo("a")),
    )
    .unwrap();
    scratch_git(meta.dir.path(), &["add", "flows"]);
    scratch_git(meta.dir.path(), &["commit", "-q", "-m", "outer"]);
    let outer_refs = scratch_git(meta.dir.path(), &["for-each-ref"]);
    std::fs::rename(meta.root.join(".git"), meta.dir.path().join("moved.git")).unwrap();
    let app = app(&meta).await;
    let (log, _capturing) = Log::capture();
    let (status, body) = call(&app, Method::GET, "/v1/flows/a", None).await;
    assert_eq!((status, body["error"].as_str()), (500, Some("git_failed")));
    assert!(!body.to_string().contains(meta.dir.path().to_str().unwrap()));
    let lines = request_failed_lines(&floored(log.lines("request failed: "))); // any level; text only
    assert_eq!(lines, ["git could not read META (exit status 128)"]);
    assert_eq!(scratch_git(meta.dir.path(), &["for-each-ref"]), outer_refs);
}

#[test]
#[should_panic(expected = "a `request failed: ` line is logged at another level than ERROR")]
fn a_request_failed_line_at_another_level_fails_the_pin() {
    let warned =
        "2026-01-01T00:00:00.000000Z  WARN flows: request failed: git could not read META \
                  (exit status 128)"
            .to_owned();
    request_failed_lines(&[warned]);
}

#[test]
fn every_flow_wire_type_round_trips() {
    let record = json!({"flow": demo("a"), "where": "main_fetched", "branch": null, "revision": "0".repeat(40),
                        "problem": {"path": "flows[0].id", "message": "m"},
                        "not_run": [{"id": "tag-loop", "step": "a", "message": "Loops are not run by Helmsmith yet."}],
                        "read_only": false});
    assert_eq!(
        serde_json::to_value(serde_json::from_value::<FlowRecord>(record.clone()).unwrap())
            .unwrap(),
        record
    );
    let list = json!({"flows": [{"id": "a", "description": null, "where": "branch", "branch": "flows/a",
                      "revision": "0".repeat(40), "valid": true, "problem": null, "not_run": 0, "deleted": false,
                      "read_only": false}],
                      "left_out": 0, "unreadable": [{"file": "flows", "reason": "r"}], "kept": "meta"});
    assert_eq!(
        serde_json::to_value(serde_json::from_value::<FlowList>(list.clone()).unwrap()).unwrap(),
        list
    );
    assert!(serde_json::from_value::<SaveFlowRequest>(
        json!({"flow": {}, "base_revision": null, "x": 1})
    )
    .is_err());
    let replace =
        serde_json::from_value::<SaveFlowRequest>(json!({"flow": {}, "base_revision": null}))
            .unwrap();
    assert!(!replace.replace);
    assert!(
        serde_json::from_value::<DeleteFlowRequest>(json!({"base_revision": "r", "x": 1})).is_err()
    );
    assert_eq!(
        serde_json::to_value(FlowErrorBody {
            error: "e".into(),
            message: "m".into(),
            problem: None
        })
        .unwrap(),
        json!({"error": "e", "message": "m"})
    );
}
