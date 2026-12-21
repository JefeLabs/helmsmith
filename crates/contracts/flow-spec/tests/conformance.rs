//! flow-spec's conformance fixtures, replayed.

mod common;

use helmsmith_flow_spec::expression::{eval_expression, resolve_value};
use helmsmith_flow_spec::schema::schema_violations;
use helmsmith_flow_spec::validate::{validate_catalog, validate_flow, ValidateOptions};
use helmsmith_flow_spec::Expression;

#[test]
fn expression_cases_replay() {
    for case in &common::conformance().expression_cases {
        let expr: Expression = serde_json::from_value(case.expr.clone()).unwrap();
        assert_eq!(
            eval_expression(&expr, &case.state),
            Ok(case.expected),
            "{}",
            case.name
        );
        if let Some(expected) = &case.expected_value {
            let got = resolve_value(&expr, &case.state).unwrap().to_value();
            assert!(
                got.as_ref().is_some_and(|g| common::json_eq(g, expected)),
                "{}: {got:?}",
                case.name
            );
        }
    }
}

#[test]
fn schema_cases_replay() {
    for case in &common::conformance().schema_cases {
        let issues = schema_violations(&case.value, &case.schema);
        if case.valid {
            assert!(issues.is_empty(), "{}: {issues:?}", case.name);
        } else {
            assert!(!issues.is_empty(), "{}", case.name);
            if let Some(part) = &case.violation_includes {
                assert!(
                    issues.join("\n").contains(part.as_str()),
                    "{}: {issues:?}",
                    case.name
                );
            }
        }
    }
}

#[test]
fn validation_cases_replay() {
    for case in &common::conformance().validation_cases {
        let got = validate_catalog(&case.catalog, "fixture", &ValidateOptions::default());
        if case.valid {
            assert!(got.is_ok(), "{}: {got:?}", case.name);
        } else {
            let e = got.expect_err(&case.name);
            if let Some(part) = &case.error_includes {
                assert!(
                    e.message.contains(part.as_str()),
                    "{}: {}",
                    case.name,
                    e.message
                );
            }
        }
    }
}

#[test]
fn unsupported_cases_replay_as_an_exact_sorted_list() {
    // A list, not a set: "js in every live expression position…" expects expression-js six times.
    for case in &common::conformance().unsupported_cases {
        let reports = validate_flow(&case.flow, "fixture", &ValidateOptions::default())
            .unwrap_or_else(|e| panic!("{}: {e}", case.name));
        let mut got: Vec<_> = reports.iter().map(|r| r.feature.clone()).collect();
        let mut want = case.expected_features.clone();
        got.sort();
        want.sort();
        assert_eq!(got, want, "{}", case.name);
    }
}
