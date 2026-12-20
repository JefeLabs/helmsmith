mod common;

use common::{agent_flow, demo, with};
use helmsmith_flow_spec::shape::{
    flow_shape, pointer_to_path, shape_check, Shape, SCHEMA_ARTIFACT,
};
use serde_json::{json, Value};

#[test]
fn the_artifact_is_draft_07_with_flow_spec_s_ten_roots() {
    let artifact: Value = serde_json::from_str(SCHEMA_ARTIFACT).unwrap();
    assert_eq!(
        artifact["$schema"],
        "http://json-schema.org/draft-07/schema#"
    );
    let mut roots: Vec<_> = artifact["definitions"]["FlowSpecSchemaRoots"]["properties"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    roots.sort();
    assert_eq!(
        roots,
        [
            "approvalClaim",
            "approvalRequest",
            "approvalResume",
            "catalog",
            "changedFile",
            "flow",
            "jobIntent",
            "nodeExit",
            "runState",
            "suspendRequest"
        ]
    );
}

#[test]
fn every_valid_fixture_flow_fits_the_artifact() {
    // A failure here means flow-spec's fixtures and its artifact disagree: stop and report, never loosen.
    let c = common::conformance();
    for case in c.validation_cases.iter().filter(|c| c.valid) {
        assert_eq!(
            shape_check(Shape::Catalog, &case.catalog),
            Ok(()),
            "{}",
            case.name
        );
    }
    for case in &c.unsupported_cases {
        assert_eq!(
            shape_check(Shape::Flow, &case.flow),
            Ok(()),
            "{}",
            case.name
        );
    }
}

#[test]
fn an_unknown_field_is_refused_at_its_place() {
    let e = flow_shape(&with(demo(), "/colour", json!("red")), "fixture").unwrap_err();
    assert_eq!(e.path, "flows[0]");
    assert!(
        e.message
            .starts_with("fixture: flows[0] does not match flow-spec's schema: "),
        "{}",
        e.message
    );
    let e = flow_shape(&with(demo(), "/nodes/1/colour", json!("red")), "fixture").unwrap_err();
    assert_eq!(e.path, "flows[0].nodes[1]");
}

#[test]
fn a_misspelled_field_in_an_agent_s_definition_is_refused() {
    // Review Focus 1: flow-spec's validator lets this through.
    let flow = agent_flow(
        json!({"id": "a", "role": "Builder", "adapter": "claude-code-cli", "systemprompt": "Be brief."}),
    );
    let e = flow_shape(&flow, "fixture").unwrap_err();
    assert!(e.path.starts_with("flows[0].nodes[1]"), "{}", e.path);
}

#[test]
fn pointers_read_as_flow_spec_paths() {
    assert_eq!(pointer_to_path(""), "");
    assert_eq!(pointer_to_path("/nodes/1/config"), ".nodes[1].config");
    assert_eq!(pointer_to_path("/a~1b/c~0d"), ".a/b.c~d");
}
