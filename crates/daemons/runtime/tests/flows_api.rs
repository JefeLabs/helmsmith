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
use serde_json::{json, Value};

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
async fn the_list_names_each_flow_s_first_steps_and_counts_them() {
    isolate_git_config();
    let ids: Vec<String> = (1..=8).map(|n| format!("s{n}")).collect();
    let mut nodes = vec![json!({"id": "s1", "kind": "trigger", "config": {"kind": "manual"}})];
    nodes.extend(ids[1..].iter().map(|id| {
        json!({"id": id, "kind": "transform",
               "config": {"expression": {"kind": "literal", "value": 1}}})
    }));
    let edges: Vec<Value> = ids
        .windows(2)
        .map(|pair| json!({"from": pair[0], "to": pair[1], "type": "sequence"}))
        .collect();
    let long = json!({"id": "long", "nodes": nodes, "edges": edges});
    let review = json!({"id": "implement-and-review", "nodes": [
        {"id": "start", "kind": "trigger", "config": {"kind": "manual"}},
        {"id": "implement", "kind": "transform", "config": {"expression": {"kind": "literal", "value": 1}}},
        {"id": "review", "kind": "transform", "config": {"expression": {"kind": "literal", "value": 2}}},
        {"id": "accepted", "kind": "transform", "config": {"expression": {"kind": "literal", "value": 3}}}
    ], "edges": [
        {"from": "start", "to": "implement", "type": "sequence"},
        {"from": "implement", "to": "review", "type": "sequence"},
        {"from": "review", "to": "accepted", "type": "sequence"}
    ]});
    let (_meta, app) = holding(
        Kept::Meta,
        &[
            ("long", pretty(&long)),
            ("implement-and-review", pretty(&review)),
        ],
    )
    .await;
    let (status, list) = call(&app, Method::GET, "/v1/flows", None).await;
    assert_eq!(status, 200, "{list}");
    let steps = |id: &str| {
        let flow = list["flows"]
            .as_array()
            .must()
            .iter()
            .find(|f| f["id"] == id)
            .must()
            .clone();
        (flow["steps"].clone(), flow["step_count"].as_u64())
    };
    assert_eq!(
        steps("long"),
        (json!(["s1", "s2", "s3", "s4", "s5", "s6"]), Some(8))
    );
    assert_eq!(
        steps("implement-and-review"),
        (json!(["start", "implement", "review", "accepted"]), Some(4))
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
async fn an_unreadable_entry_is_replaced_or_deleted_from_what_the_list_shows() {
    // Such an entry has no revision anywhere, so the base a client has is null.
    isolate_git_config();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("target.flow.json");
    std::fs::write(&target, pretty(&demo("x"))).unwrap();
    for kept in [Kept::Meta, Kept::Runtime] {
        for bad in [Bad::NotJson, Bad::TooLarge, Bad::Link] {
            for delete in [false, true] {
                let case = format!("{kept:?} {bad:?} delete: {delete}");
                let (meta, app, line) = holding_bad(kept, bad, &target).await;
                let (status, list) = call(&app, Method::GET, "/v1/flows", None).await;
                assert_eq!(
                    (status, &list["flows"], files(&list)),
                    (200, &json!([]), vec![line]),
                    "{case}"
                );
                if delete {
                    let body = json!({"base_revision": null});
                    let (status, body) =
                        call(&app, Method::DELETE, "/v1/flows/x", Some(body)).await;
                    assert_eq!(status, 204, "{case}: {body}");
                } else {
                    let body = json!({"flow": demo("x"), "base_revision": null, "replace": true});
                    let (status, body) = call(&app, Method::PUT, "/v1/flows/x", Some(body)).await;
                    assert_eq!(status, 200, "{case}: {body}");
                    let (status, record) = call(&app, Method::GET, "/v1/flows/x", None).await;
                    assert_eq!((status, &record["flow"]), (200, &demo("x")), "{case}");
                }
                let (_, list) = call(&app, Method::GET, "/v1/flows", None).await;
                let shown = (
                    list["flows"][0]["id"].as_str(),
                    list["flows"][0]["deleted"].as_bool(),
                );
                let file = meta.home.path().join("flows/x.flow.json");
                match (kept, delete) {
                    (Kept::Meta, _) => assert_eq!(shown, (Some("x"), Some(delete)), "{case}"),
                    (Kept::Runtime, true) => {
                        assert!(std::fs::symlink_metadata(&file).is_err(), "{case}")
                    }
                    (Kept::Runtime, false) => {
                        assert!(
                            std::fs::symlink_metadata(&file).unwrap().is_file(),
                            "{case}"
                        );
                        assert_eq!(std::fs::read_to_string(&file).unwrap(), pretty(&demo("x")));
                    }
                }
                assert_eq!(
                    std::fs::read_to_string(&target).unwrap(),
                    pretty(&demo("x")),
                    "{case}"
                );
            }
        }
    }
}

#[tokio::test]
async fn a_null_base_is_refused_for_a_flow_the_list_shows() {
    isolate_git_config();
    let files = valid_invalid_newer_and_not_json();
    for kept in [Kept::Meta, Kept::Runtime] {
        let (_meta, app) = holding(kept, &files).await;
        let (_, list) = call(&app, Method::GET, "/v1/flows", None).await;
        assert_eq!(
            flags(&list),
            [
                ("i".to_owned(), Some(false), Some(false)),
                ("r".to_owned(), Some(false), Some(true)),
                ("v".to_owned(), Some(true), Some(false))
            ],
            "{kept:?}"
        );
        let stale = match kept {
            Kept::Meta => "0".repeat(40),
            Kept::Runtime => "runtime:000000000000".to_owned(),
        };
        let save = |id: &str, base: Value, replace: bool| json!({"flow": demo(id), "base_revision": base, "replace": replace});
        for (method, id, body, code) in [
            (
                Method::PUT,
                "v",
                save("v", Value::Null, true),
                "flow_changed",
            ),
            (
                Method::DELETE,
                "v",
                json!({"base_revision": null}),
                "flow_changed",
            ),
            (
                Method::DELETE,
                "i",
                json!({"base_revision": null}),
                "flow_changed",
            ),
            (
                Method::PUT,
                "r",
                save("r", Value::Null, true),
                "flow_made_by_newer_helmsmith",
            ),
            (
                Method::DELETE,
                "r",
                json!({"base_revision": null}),
                "flow_made_by_newer_helmsmith",
            ),
            (
                Method::PUT,
                "x",
                save("x", Value::Null, false),
                "flow_replace_needed",
            ),
            (
                Method::PUT,
                "i",
                save("i", json!(stale), true),
                "flow_changed",
            ),
            (
                Method::DELETE,
                "x",
                json!({"base_revision": stale}),
                "flow_changed",
            ),
        ] {
            let case = format!("{kept:?} {method} {id} {body}");
            let (status, answer) = call(&app, method, &format!("/v1/flows/{id}"), Some(body)).await;
            assert_eq!(
                (status, answer["error"].as_str()),
                (409, Some(code)),
                "{case}"
            );
        }
        let (_, after) = call(&app, Method::GET, "/v1/flows", None).await;
        assert_eq!(after, list, "{kept:?}: nothing changed");
        // A flow with a problem is replaced from a null base too: the confirmation is the act.
        let (status, body) = call(
            &app,
            Method::PUT,
            "/v1/flows/i",
            Some(save("i", Value::Null, true)),
        )
        .await;
        assert_eq!(status, 200, "{kept:?}: {body}");
    }
}

/// A valid flow `v`, a flow `i` with a problem, a flow `r` this build does
/// not understand, and a file `x` that is not JSON.
fn valid_invalid_newer_and_not_json() -> [(&'static str, String); 4] {
    let mut invalid = demo("i");
    invalid["description"] = json!(7);
    let mut newer = demo("r");
    newer["retries"] = json!(3);
    [
        ("v", pretty(&demo("v"))),
        ("i", pretty(&invalid)),
        ("r", pretty(&newer)),
        ("x", "{".to_owned()),
    ]
}

/// Each flow the list shows: its id, whether it is valid, and whether it
/// is read-only.
fn flags(list: &Value) -> Vec<(String, Option<bool>, Option<bool>)> {
    list["flows"]
        .as_array()
        .must()
        .iter()
        .map(|f| {
            (
                f["id"].as_str().must().to_owned(),
                f["valid"].as_bool(),
                f["read_only"].as_bool(),
            )
        })
        .collect()
}

/// Where a runtime's flows are kept in a test.
#[derive(Debug, Clone, Copy)]
enum Kept {
    Meta,
    Runtime,
}

/// An entry at `x` that is not a flow at all.
#[derive(Debug, Clone, Copy)]
enum Bad {
    NotJson,
    TooLarge,
    /// In META a link entry; in the runtime folder a link to `target`.
    Link,
}

/// A runtime keeping its flows in `kept`, holding `files` (an id and its
/// text): on META's `main`, or in the runtime's folder with no META named.
async fn holding(kept: Kept, files: &[(&str, String)]) -> (Meta, axum::Router) {
    let meta = Meta::new().await;
    match kept {
        Kept::Meta => {
            let paths: Vec<(String, &str)> = files
                .iter()
                .map(|(id, text)| (format!("flows/{id}.flow.json"), text.as_str()))
                .collect();
            let entries: Vec<(&str, Option<&str>)> = paths
                .iter()
                .map(|(path, text)| (path.as_str(), Some(*text)))
                .collect();
            meta.commit("main", &entries, "flows");
        }
        Kept::Runtime => {
            meta.unname().await;
            let folder = meta.home.path().join("flows");
            std::fs::create_dir(&folder).must();
            for (id, text) in files {
                std::fs::write(folder.join(format!("{id}.flow.json")), text).must();
            }
        }
    }
    let app = app(&meta).await;
    let (_, list) = call(&app, Method::GET, "/v1/flows", None).await;
    let expected = match kept {
        Kept::Meta => "meta",
        Kept::Runtime => "runtime",
    };
    assert_eq!(list["kept"].as_str(), Some(expected));
    (meta, app)
}

/// [`holding`] the entry `bad` at `x`, and the line the list names it by.
async fn holding_bad(
    kept: Kept,
    bad: Bad,
    target: &std::path::Path,
) -> (Meta, axum::Router, String) {
    let text = match bad {
        Bad::NotJson | Bad::Link => "{".to_owned(),
        Bad::TooLarge => "x".repeat(600 * 1024),
    };
    let files = [("x", text)];
    let (meta, app) = match (kept, bad) {
        (_, Bad::NotJson | Bad::TooLarge) => holding(kept, &files).await,
        (Kept::Meta, Bad::Link) => {
            let (meta, app) = holding(kept, &[]).await;
            meta.commit_entries("main", &[("120000", "flows/x.flow.json")]);
            (meta, app)
        }
        (Kept::Runtime, Bad::Link) => {
            let (meta, app) = holding(kept, &[]).await;
            std::os::unix::fs::symlink(target, meta.home.path().join("flows/x.flow.json")).must();
            (meta, app)
        }
    };
    let line = match kept {
        Kept::Meta => "flows/x.flow.json",
        Kept::Runtime => "x.flow.json (this runtime)",
    };
    (meta, app, line.to_owned())
}

/// The files the list's `unreadable` names.
fn files(list: &Value) -> Vec<String> {
    list["unreadable"]
        .as_array()
        .must()
        .iter()
        .map(|line| line["file"].as_str().must().to_owned())
        .collect()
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
                      "read_only": false, "steps": ["t", "a"], "step_count": 2}],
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
        serde_json::from_value::<DeleteFlowRequest>(json!({"base_revision": null})).unwrap(),
        DeleteFlowRequest {
            base_revision: None
        }
    );
    assert_eq!(
        serde_json::to_value(FlowErrorBody {
            error: "e".into(),
            message: "m".into(),
            problem: None,
            not_run: None
        })
        .unwrap(),
        json!({"error": "e", "message": "m"})
    );
}
