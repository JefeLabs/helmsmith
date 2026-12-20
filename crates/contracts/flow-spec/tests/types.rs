mod common;

use common::{agent_flow, demo, with};
use helmsmith_flow_spec::{
    Catalog, CatalogError, Expression, FlowDef, StepConfig, StepKind, TaskStep,
};
use serde_json::json;

#[test]
fn the_conformance_file_holds_every_set() {
    let c = common::conformance();
    assert!(c.expression_cases.len() >= 28);
    assert!(c.validation_cases.len() >= 38);
    assert!(c.schema_cases.len() >= 10);
    assert!(c.unsupported_cases.len() >= 5);
}

#[test]
fn every_valid_fixture_round_trips_to_equal_json() {
    let c = common::conformance();
    for case in c.validation_cases.iter().filter(|c| c.valid) {
        let typed: Catalog = serde_json::from_value(case.catalog.clone())
            .unwrap_or_else(|e| panic!("{}: {e}", case.name));
        assert_eq!(
            serde_json::to_value(&typed).unwrap(),
            case.catalog,
            "{}",
            case.name
        );
    }
    for case in &c.unsupported_cases {
        let typed: FlowDef = serde_json::from_value(case.flow.clone())
            .unwrap_or_else(|e| panic!("{}: {e}", case.name));
        assert_eq!(
            serde_json::to_value(&typed).unwrap(),
            case.flow,
            "{}",
            case.name
        );
    }
    for case in &c.expression_cases {
        let typed: Expression = serde_json::from_value(case.expr.clone())
            .unwrap_or_else(|e| panic!("{}: {e}", case.name));
        assert_eq!(
            serde_json::to_value(&typed).unwrap(),
            case.expr,
            "{}",
            case.name
        );
    }
}

#[test]
fn unknown_fields_are_refused_everywhere() {
    // demo() is flow-spec's VALID_FLOW: trigger "t" (manual), transform "a" (literal 1), t -> a.
    for (place, flow) in [
        ("the flow", with(demo(), "/colour", json!("red"))),
        ("a step", with(demo(), "/nodes/1/colour", json!("red"))),
        ("an edge", with(demo(), "/edges/0/colour", json!("red"))),
        (
            "an expression",
            with(demo(), "/nodes/1/config/expression/colour", json!("red")),
        ),
        (
            "an agent",
            agent_flow(
                json!({"id": "a", "role": "Builder", "adapter": "claude-code-cli", "systemprompt": "x"}),
            ),
        ),
    ] {
        assert!(serde_json::from_value::<FlowDef>(flow).is_err(), "{place}");
    }
}

#[test]
fn a_step_s_config_is_read_by_its_kind() {
    let flow: FlowDef = serde_json::from_value(demo()).unwrap();
    assert!(matches!(flow.nodes[1].config, StepConfig::Transform(_)));
    assert!(
        serde_json::from_value::<FlowDef>(with(demo(), "/nodes/1/kind", json!("tool"))).is_err()
    );
}

#[test]
fn numbers_keep_their_json_form() {
    let flow = with(
        demo(),
        "/nodes/1/policy",
        json!({"retry": {"maxAttempts": 3}, "timeout": 2.5}),
    );
    // node's JSON.stringify of the same flow: keys in the order written.
    let node = "{\"id\":\"demo\",\"nodes\":[{\"id\":\"t\",\"kind\":\"trigger\",\"config\":{\"kind\":\"manual\"}},\
        {\"id\":\"a\",\"kind\":\"transform\",\"config\":{\"expression\":{\"kind\":\"literal\",\"value\":1}},\
        \"policy\":{\"retry\":{\"maxAttempts\":3},\"timeout\":2.5}}],\
        \"edges\":[{\"from\":\"t\",\"to\":\"a\",\"type\":\"sequence\"}]}";
    assert_eq!(serde_json::to_string(&flow).unwrap(), node);
    // The typed flow writes 3, never 3.0. Its fields come in the types'
    // order, which is the file's here except an edge's tag, written first.
    let typed: FlowDef = serde_json::from_value(flow.clone()).unwrap();
    assert_eq!(
        serde_json::to_string(&typed).unwrap(),
        node.replace(
            "{\"from\":\"t\",\"to\":\"a\",\"type\":\"sequence\"}",
            "{\"type\":\"sequence\",\"from\":\"t\",\"to\":\"a\"}"
        )
    );
}

#[test]
fn a_catalog_error_reads_as_flow_spec_s_message_and_keeps_its_place_apart() {
    let e = CatalogError::new(
        "flows[0].id",
        "fixture: flows[0].id must be a non-empty string",
    );
    assert_eq!(
        e.to_string(),
        "fixture: flows[0].id must be a non-empty string"
    );
    assert_eq!(e.path, "flows[0].id");
}

#[test]
fn a_kind_with_no_fields_still_refuses_an_unknown_one() {
    for (place, flow) in [
        (
            "a manual trigger",
            with(demo(), "/nodes/0/config/colour", json!("red")),
        ),
        (
            "an output kind",
            with(
                demo(),
                "/output",
                json!({"kind": "agent-text", "colour": "red"}),
            ),
        ),
        (
            "a node's output",
            with(
                demo(),
                "/nodes/1/output",
                json!({"kind": "text", "colour": "red"}),
            ),
        ),
        (
            "a join",
            with(
                demo(),
                "/nodes/1/joinStrategy",
                json!({"nOfM": 1, "colour": "red"}),
            ),
        ),
    ] {
        assert!(serde_json::from_value::<FlowDef>(flow).is_err(), "{place}");
    }
}

#[test]
fn a_step_s_kind_is_read_from_its_config() {
    let flow: FlowDef = serde_json::from_value(demo()).unwrap();
    assert_eq!(
        flow.nodes.iter().map(TaskStep::kind).collect::<Vec<_>>(),
        [StepKind::Trigger, StepKind::Transform]
    );
    let written = serde_json::to_value(&flow).unwrap();
    assert_eq!(written["nodes"][1]["kind"], "transform");
}
