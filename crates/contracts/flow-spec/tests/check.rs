mod common;

use common::{agent_flow, chain, demo, with};
use helmsmith_flow_spec::check::check_flow;
use helmsmith_flow_spec::validate::{validate_flow, ValidateOptions};
use serde_json::json;

#[test]
fn flow_spec_s_sentence_comes_before_the_schema_s() {
    let flow = with(
        demo(),
        "/nodes/1/config/expression",
        json!({"kind": "compare", "lhs": {"kind": "literal", "value": 1}, "op": "~=", "rhs": {"kind": "literal", "value": 1}}),
    );
    let e = check_flow(&flow, "fixture").unwrap_err();
    assert!(e.message.contains("op must be one of"), "{}", e.message);
}

#[test]
fn an_unknown_field_the_validator_lets_through_is_refused() {
    // flow-spec's validator ignores a field it does not know; the schema refuses it.
    let flow = agent_flow(
        json!({"id": "a", "role": "Builder", "adapter": "claude-code-cli", "systemprompt": "Be brief."}),
    );
    assert!(validate_flow(&flow, "fixture", &ValidateOptions::default()).is_ok());
    let e = check_flow(&flow, "fixture").unwrap_err();
    assert!(
        e.message.contains("does not match flow-spec's schema"),
        "{}",
        e.message
    );
}

#[test]
fn a_good_flow_comes_back_typed_with_its_reports() {
    let checked = check_flow(&demo(), "fixture").unwrap();
    assert_eq!(checked.flow().id, "demo");
    assert_eq!(checked.flow().nodes.len(), 2);
    assert!(checked.unsupported().is_empty());
}

#[test]
fn a_long_flow_is_checked_and_a_huge_one_refused() {
    assert!(check_flow(&chain(1_000, Some("all")), "fixture").is_ok());
    let e = check_flow(&chain(20_000, None), "fixture").unwrap_err();
    assert_eq!(
        e.message,
        "fixture: flows[0].nodes: This flow has 20,000 steps; Helmsmith runs flows of at most \
        1,000 steps."
    );
}

#[test]
fn an_output_schema_naming_an_inherited_name_is_refused_at_load() {
    let flow = with(
        demo(),
        "/output",
        json!({"kind": "structured", "schema": {"type": "object",
            "properties": {"constructor": {"type": "string"}}}}),
    );
    let e = check_flow(&flow, "fixture").unwrap_err();
    assert_eq!(e.path, "flows[0].output.schema.properties.constructor");
    assert_eq!(
        e.message,
        "fixture: flows[0].output.schema.properties.constructor: \"constructor\" is a name \
        every JavaScript object already has, so Helmsmith cannot check it reliably: give the \
        field another name."
    );
}
