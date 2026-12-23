//! The queue's groups and caps as the app reads them: `GET /v1/queue-groups`.
//! Git runs only in the test's own repositories.

mod common;
#[path = "common/flow_runs.rs"]
mod flow_runs;
#[path = "common/flows.rs"]
mod flows_support;

use axum::http::Method;
use flow_runs::*;
use flows_support::{call, isolate_git_config, Must};
use helmsmith_protocol::ids::GroupId;
use helmsmith_protocol::queue::{QueueCap, QueueGroup};
use serde_json::json;

use common::sets::daemon_git;

#[tokio::test]
async fn get_answers_groups_by_rank_and_caps_by_name() {
    isolate_git_config();
    daemon_git();
    let s = StartWorld::new().await;
    let app = app_with_runs(&s).await;
    let (status, empty) = call(&app, Method::GET, "/v1/queue-groups", None).await;
    assert_eq!((status, empty), (200, json!({"groups": [], "caps": []})));

    let (later, sooner) = (GroupId::new(), GroupId::new());
    let intents = &s.fx.intents;
    for (name, max) in [("zeta", 2), ("alpha", 1)] {
        intents
            .put_queue_cap(QueueCap {
                name: name.into(),
                max,
                label: format!("the {name} share"),
            })
            .await
            .must();
    }
    intents
        .put_queue_group(QueueGroup {
            id: later,
            rank: 9,
            cap: Some("zeta".into()),
            hold: None,
        })
        .await
        .must();
    intents
        .put_queue_group(QueueGroup {
            id: sooner,
            rank: 1,
            cap: None,
            hold: Some("Waiting for the plan's approval.".into()),
        })
        .await
        .must();

    let (status, body) = call(&app, Method::GET, "/v1/queue-groups", None).await;
    assert_eq!(status, 200);
    assert_eq!(
        body["groups"],
        json!([
            {"id": sooner, "rank": 1, "hold": "Waiting for the plan's approval."},
            {"id": later, "rank": 9, "cap": "zeta"}
        ])
    );
    let names: Vec<&str> = body["caps"]
        .as_array()
        .must()
        .iter()
        .map(|c| c["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(names, ["alpha", "zeta"]);
    assert_eq!(
        body["caps"][0],
        json!({"name": "alpha", "max": 1, "label": "the alpha share"})
    );
}
