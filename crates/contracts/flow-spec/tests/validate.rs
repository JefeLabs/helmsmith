mod common;

use common::{agent_flow, demo, with};
use helmsmith_flow_spec::validate::{validate_catalog, validate_flow, ValidateOptions};
use serde_json::json;

#[test]
fn an_error_carries_its_path_apart_from_its_sentence() {
    let flow = with(
        demo(),
        "/nodes/1",
        json!({"id": "a", "kind": "tool", "config": {}}),
    );
    let e = validate_flow(&flow, "fixture", &ValidateOptions::default()).unwrap_err();
    assert_eq!(e.path, "flows[0].nodes[1].config.toolId");
    assert_eq!(
        e.message,
        "fixture: flows[0].nodes[1].config.toolId must be a non-empty string"
    );
}

#[test]
fn a_message_quotes_values_as_json_stringify_does() {
    let e = validate_flow(
        &with(demo(), "/nodes/1/kind", json!("bogus")),
        "fixture",
        &ValidateOptions::default(),
    )
    .unwrap_err();
    assert_eq!(
        e.message,
        "fixture: flows[0].nodes[1].kind must be one of: agent, tool, script, transform, gate, \
        subflow, trigger, publish (got \"bogus\")"
    );
    let mut flow = demo();
    flow["nodes"][1].as_object_mut().unwrap().remove("kind");
    let e = validate_flow(&flow, "fixture", &ValidateOptions::default()).unwrap_err();
    assert!(e.message.ends_with("(got undefined)"), "{}", e.message);
}

#[test]
fn the_first_error_is_the_one_reported() {
    let mut flow = with(demo(), "/edges/0/to", json!("ghost"));
    flow["nodes"][0]["id"] = json!("");
    let e = validate_flow(&flow, "fixture", &ValidateOptions::default()).unwrap_err();
    assert_eq!(
        e.message,
        "fixture: flows[0].nodes[0].id must be a non-empty string"
    );
}

#[test]
fn cron_splits_on_javascript_whitespace() {
    let ok = with(
        demo(),
        "/nodes/0/config",
        json!({"kind": "schedule", "cron": "*/15\u{a0}9-17 * * 1-5"}),
    );
    assert!(validate_flow(&ok, "fixture", &ValidateOptions::default()).is_ok());
    let nel = with(
        demo(),
        "/nodes/0/config",
        json!({"kind": "schedule", "cron": "* * * *\u{85}*"}),
    );
    let e = validate_flow(&nel, "fixture", &ValidateOptions::default()).unwrap_err();
    assert_eq!(
        e.message,
        "fixture: flows[0].nodes[0].config.cron must have 5 fields \
        (minute hour day-of-month month day-of-week) — got 4"
    );
}

#[test]
fn bootstrap_follows_the_cli_suffix_or_the_caller_s_list() {
    let agy = agent_flow(
        json!({"id": "a", "role": "Builder", "adapter": "agy-cli", "bootstrap": [{"run": ["agy", "--version"]}]}),
    );
    assert!(validate_flow(&agy, "fixture", &ValidateOptions::default()).is_ok());
    let only_claude = ValidateOptions {
        cli_adapters: Some(vec!["claude-code-cli".into()]),
    };
    let e = validate_flow(&agy, "fixture", &only_claude).unwrap_err();
    assert!(
        e.message
            .contains("is only supported on CLI-backed adapters (got \"agy-cli\")"),
        "{}",
        e.message
    );
}

#[test]
fn a_catalog_s_own_errors_name_no_flow() {
    let opts = ValidateOptions::default();
    let e = validate_catalog(&json!("flows"), "fixture", &opts).unwrap_err();
    assert_eq!(
        (e.path.as_str(), e.message.as_str()),
        ("", "fixture: top-level must be an object")
    );
    let e = validate_catalog(&json!([]), "fixture", &opts).unwrap_err();
    assert_eq!(e.message, "fixture: missing \"flows\" array");
    let e = validate_catalog(&json!({"flows": [demo(), demo()]}), "fixture", &opts).unwrap_err();
    assert_eq!(e.message, "fixture: duplicate flow id \"demo\"");
    let e = validate_catalog(&json!({"flows": [demo(), 7]}), "fixture", &opts).unwrap_err();
    assert_eq!(
        (e.path.as_str(), e.message.as_str()),
        ("flows[1]", "fixture: flows[1] must be an object")
    );
}

#[test]
fn accepts_and_fallback_name_their_entries() {
    let opts = ValidateOptions::default();
    let agent = |extra: serde_json::Value| {
        let mut a = json!({"id": "a", "role": "Builder", "adapter": "claude-code-cli"});
        a.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        agent_flow(a)
    };
    let e = validate_flow(
        &agent(json!({"accepts": {"cheap": ["haiku"]}})),
        "fixture",
        &opts,
    )
    .unwrap_err();
    assert_eq!(
        e.message,
        "fixture: flows[0].nodes[1].config.agent.accepts[\"cheap\"][0] must be of the form \
        \"<provider>:<model>\" or \"<tool>:<provider>:<model>\" (got \"haiku\")"
    );
    let e = validate_flow(
        &agent(json!({"fallbackOn": "RateLimitError"})),
        "fixture",
        &opts,
    )
    .unwrap_err();
    assert!(e.message.ends_with("— got string"), "{}", e.message);
    let e = validate_flow(&agent(json!({"fallbackOn": ["Oops"]})), "fixture", &opts).unwrap_err();
    assert_eq!(
        e.message,
        "fixture: flows[0].nodes[1].config.agent.fallbackOn[0] = \"Oops\" is not a known AdapterError \
        subclass. Valid: AdapterError, AuthError, BillingError, ConfigError, NetworkError, ProviderError, \
        RateLimitError"
    );
}
