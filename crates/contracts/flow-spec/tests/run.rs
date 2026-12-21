mod common;

use common::{cmp, lit, path};
use helmsmith_flow_spec::expression::eval_expression;
use helmsmith_flow_spec::run::{
    ApprovalKind, ApprovalRequest, ApprovalResume, ChangeKind, ChangedFile, Decision, ExitKind,
    FlowRunState, NodeExit, RejectionPayload,
};
use helmsmith_flow_spec::shape::{shape_check, Shape};
use helmsmith_flow_spec::CompareOp::{Eq, Gt};
use serde_json::{json, Value};

#[test]
fn a_new_run_state_is_flow_spec_s_shape() {
    let state = FlowRunState::new("j1", json!({"intent": {"title": "Show hometowns"}}));
    assert_eq!(
        state.to_value(),
        json!({
            "jobId": "j1", "input": {"intent": {"title": "Show hometowns"}}, "output": "", "nodes": {},
            "messages": [], "attempts": {}, "lastExit": null, "rejectionPayload": null, "steering": [],
            "cancelRequested": false, "cancelReason": null, "changedFiles": []
        })
    );
    assert_eq!(shape_check(Shape::RunState, &state.to_value()), Ok(()));
}

#[test]
fn expressions_bind_against_the_run_state() {
    let mut state = FlowRunState::new("j1", json!({}));
    state.nodes.insert("review".into(), json!({"score": 0.9}));
    state.last_exit = Some(NodeExit {
        node_id: "review".into(),
        kind: ExitKind::Reject,
        error_name: None,
        error_message: None,
    });
    state.rejection_payload = Some(RejectionPayload {
        reason: "Too broad".into(),
        steering: None,
        findings: None,
        attempt: 2.0,
    });
    let v = state.to_value();
    assert_eq!(
        eval_expression(&cmp(path("$.nodes.review.score"), Gt, lit(json!(0.8))), &v),
        Ok(true)
    );
    assert_eq!(
        eval_expression(&cmp(path("$.lastExit.kind"), Eq, lit(json!("reject"))), &v),
        Ok(true)
    );
    assert_eq!(
        eval_expression(
            &cmp(path("$.rejectionPayload.attempt"), Eq, lit(json!(2))),
            &v
        ),
        Ok(true)
    );
    assert_eq!(shape_check(Shape::RunState, &v), Ok(()));
}

#[test]
fn the_approval_shapes_fit_the_artifact() {
    let request = ApprovalRequest {
        kind: ApprovalKind::Approval,
        node_id: "review".into(),
        assignee_role: "tech-lead".into(),
        sla_ms: 86_400_000.0,
        steering_inputs: None,
        content: "ok".into(),
        attempt: 1.0,
        changes: vec![],
        pr_url: None,
        diff_summary: None,
    };
    assert_eq!(
        shape_check(
            Shape::ApprovalRequest,
            &serde_json::to_value(&request).unwrap()
        ),
        Ok(())
    );
    let resume = ApprovalResume {
        decision: Decision::Reject,
        steering: Some(json!({"notes": "Split it."})),
    };
    assert_eq!(
        shape_check(
            Shape::ApprovalResume,
            &serde_json::to_value(&resume).unwrap()
        ),
        Ok(())
    );
}

#[test]
fn the_run_shapes_read_back_what_they_write() {
    let file = ChangedFile {
        id: "f1".into(),
        repo: "shop-api".into(),
        path: "src/lib.rs".into(),
        filename: "lib.rs".into(),
        change_kind: ChangeKind::TypeChanged,
        status_code: "T".into(),
        previous_path: None,
        mime_type: "text/x-rust".into(),
    };
    let mut state = FlowRunState::new("j1", json!(null));
    state.attempts.insert("review".into(), 3.0);
    state.changed_files.push(file);
    state.rejection_payload = Some(RejectionPayload {
        reason: "r".into(),
        steering: None,
        findings: Some(Value::Null),
        attempt: 1.0,
    });
    let v = state.to_value();
    assert_eq!(v["attempts"], json!({"review": 3}));
    assert_eq!(v["changedFiles"][0]["changeKind"], "type-changed");
    assert_eq!(v["rejectionPayload"]["findings"], Value::Null);
    assert_eq!(shape_check(Shape::RunState, &v), Ok(()));
    let back: FlowRunState = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(back.to_value(), v);
    let exit = NodeExit {
        node_id: "a".into(),
        kind: ExitKind::Error,
        error_name: Some("RateLimitError".into()),
        error_message: None,
    };
    assert_eq!(
        shape_check(Shape::NodeExit, &serde_json::to_value(&exit).unwrap()),
        Ok(())
    );
}
