mod common;

use common::{agent_flow, demo, with};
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
    assert_eq!(checked.flow.id, "demo");
    assert_eq!(checked.flow.nodes.len(), 2);
    assert!(checked.unsupported.is_empty());
}
