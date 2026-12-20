mod common;

use common::{agent_flow, chain, demo, wide, with};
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
    let only_claude = ValidateOptions::with_cli_adapters(vec!["claude-code-cli".into()]);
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

#[test]
fn reports_carry_flow_spec_s_places_in_its_order() {
    let c = common::conformance();
    let live = c
        .unsupported_cases
        .iter()
        .find(|c| c.flow["id"] == "live-js")
        .unwrap();
    let reports = validate_flow(&live.flow, "fixture", &ValidateOptions::default()).unwrap();
    // The place alone, apart from the sentence's label.
    assert!(reports
        .iter()
        .all(|r| r.at == format!("fixture: {}", r.path)));
    let at: Vec<_> = reports.into_iter().map(|r| r.at).collect();
    assert_eq!(
        at,
        [
            "fixture: flows[0].nodes[0].config.matcher",
            "fixture: flows[0].nodes[1].input.ctx",
            "fixture: flows[0].nodes[2].config.args.q",
            "fixture: flows[0].nodes[2].tags.loop.path",
            "fixture: flows[0].nodes[3].config.input.seed",
            "fixture: flows[0].edges[1].condition.expr",
        ]
    );
    let sink = c
        .unsupported_cases
        .iter()
        .find(|c| c.flow["id"] == "kitchen-sink")
        .unwrap();
    let reports = validate_flow(&sink.flow, "fixture", &ValidateOptions::default()).unwrap();
    assert_eq!(
        reports
            .iter()
            .map(|r| (r.feature.as_str(), r.at.as_str()))
            .collect::<Vec<_>>(),
        [
            (
                "subflow-version-pin",
                "fixture: flows[0].nodes[4].config.version"
            ),
            (
                "expression-js",
                "fixture: flows[0].nodes[3].config.assertions[0].expression"
            ),
        ]
    );
}

#[test]
fn a_join_that_can_wedge_names_its_skippable_sources() {
    let c = common::conformance();
    let case = c
        .validation_cases
        .iter()
        .find(|c| {
            c.name
                .starts_with("an 'all' join over exclusively-conditional sources")
        })
        .unwrap();
    let e = validate_catalog(&case.catalog, "fixture", &ValidateOptions::default()).unwrap_err();
    assert_eq!(
        e.message,
        "fixture: flows[0]: node \"j\" declares joinStrategy \"all\" requiring 2 of 2 source(s), \
        but only 0 are guaranteed to run on every execution path — \"a\", \"b\" can be skipped by conditional routing, \
        leaving the join waiting forever while the flow silently ends; join over always-run sources or lower the requirement"
    );
}

#[test]
fn a_brace_escape_in_a_literal_pattern_is_refused_at_load() {
    // Without the u flag JavaScript reads `\u{41}` as "u" 41 times, where
    // regress reads the code point "A".
    for pattern in ["\\u{41}", "[\\u{41}]", "^\\u{41}$"] {
        let flow = with(
            demo(),
            "/nodes/1/config/expression",
            json!({"kind": "compare", "op": "matches",
                "lhs": {"kind": "literal", "value": "A"},
                "rhs": {"kind": "literal", "value": pattern}}),
        );
        let e = validate_flow(&flow, "fixture", &ValidateOptions::default()).unwrap_err();
        assert_eq!(
            e.path, "flows[0].nodes[1].config.expression.rhs",
            "{pattern}"
        );
        assert!(
            e.message.starts_with(
                "fixture: flows[0].nodes[1].config.expression.rhs is not a valid regular \
                expression: "
            ) && e.message.contains("\\u{"),
            "{pattern}: {}",
            e.message
        );
    }
}

#[test]
fn a_flow_over_the_step_limit_is_refused_with_its_sentence() {
    // A flow's steps, its trigger counted, are bounded, so no search over
    // a huge one can run out of room.
    for (n, written, join) in [
        (20_000, "20,000", None),
        (5_000, "5,000", Some("all")),
        (1_001, "1,001", None),
    ] {
        let e = validate_flow(&chain(n, join), "fixture", &ValidateOptions::default()).unwrap_err();
        assert_eq!(e.path, "flows[0].nodes", "{n}");
        assert_eq!(
            e.message,
            format!(
                "fixture: flows[0].nodes: This flow has {written} steps; Helmsmith runs flows \
                of at most 1,000 steps."
            )
        );
    }
}

#[test]
fn a_flow_at_the_step_limit_validates() {
    for join in [None, Some("all")] {
        assert_eq!(
            validate_flow(&chain(1_000, join), "fixture", &ValidateOptions::default()),
            Ok(vec![])
        );
    }
}

#[test]
fn a_flow_over_the_connection_limit_is_refused_with_its_sentence() {
    // A flow's edges are bounded too, so no file can stall the checks.
    for (n, written) in [(10_001, "10,001"), (11_175, "11,175")] {
        let e = validate_flow(&wide(n), "fixture", &ValidateOptions::default()).unwrap_err();
        assert_eq!(e.path, "flows[0].edges", "{n}");
        assert_eq!(
            e.message,
            format!(
                "fixture: flows[0].edges: This flow has {written} connections; Helmsmith runs \
                flows of at most 10,000 connections."
            )
        );
    }
}

#[test]
fn a_flow_at_the_connection_limit_validates() {
    assert_eq!(
        validate_flow(&wide(10_000), "fixture", &ValidateOptions::default()),
        Ok(vec![])
    );
}
