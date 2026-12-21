use helmsmith_flow_spec::output::parse_flow_output;
use helmsmith_flow_spec::FlowOutputContract;
use serde_json::json;

#[test]
fn agent_text_is_the_text() {
    assert_eq!(parse_flow_output(None, "done"), Ok(json!("done")));
    assert_eq!(
        parse_flow_output(Some(&FlowOutputContract::AgentText {}), "done"),
        Ok(json!("done"))
    );
}

#[test]
fn structured_output_is_parsed_and_checked() {
    let c = FlowOutputContract::Structured {
        schema: json!({"type": "object", "required": ["verdict"]}),
    };
    assert_eq!(
        parse_flow_output(Some(&c), r#"{"verdict": "ok"}"#),
        Ok(json!({"verdict": "ok"}))
    );
    assert_eq!(
        parse_flow_output(Some(&c), "{}"),
        Err("structured output violates the declared schema: $.verdict: required property is missing".into())
    );
    let e = parse_flow_output(Some(&c), "not json").unwrap_err();
    assert!(
        e.starts_with(
            "flow declares output.kind 'structured' but the terminal output is not valid JSON: "
        ),
        "{e}"
    );
}

#[test]
fn output_that_makes_work_is_not_parsed_here() {
    assert_eq!(
        parse_flow_output(Some(&FlowOutputContract::JobIntent {}), "{}"),
        Err("A flow that makes new work is not run by Helmsmith yet.".into())
    );
}

#[test]
fn every_violation_is_listed_and_text_around_json_is_refused() {
    let c = FlowOutputContract::Structured {
        schema: json!({"type": "object", "properties": {"n": {"type": "number"}, "s": {"type": "string"}}}),
    };
    assert_eq!(
        parse_flow_output(Some(&c), r#" {"n": "1", "s": 2} "#),
        Err(
            "structured output violates the declared schema: $.n: expected number, got string; \
             $.s: expected string, got number"
                .into()
        )
    );
    assert!(parse_flow_output(Some(&c), "Here it is: {}").is_err());
}
