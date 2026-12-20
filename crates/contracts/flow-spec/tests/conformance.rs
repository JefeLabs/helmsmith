//! flow-spec's conformance fixtures, replayed.

mod common;

use helmsmith_flow_spec::expression::{eval_expression, resolve_value};
use helmsmith_flow_spec::schema::schema_violations;
use helmsmith_flow_spec::validate::{validate_catalog, ValidateOptions};
use helmsmith_flow_spec::Expression;

/// The cases the validator's graph rules decide, not yet ported.
const PART_TWO: [&str; 4] = [
    "cycles on non-reject edges are rejected",
    "an 'all' join over exclusively-conditional sources is rejected (it can never be satisfied)",
    "an nOfM join requiring more sources than are guaranteed is rejected",
    "a join node inside a reject cycle is rejected (the once-per-run barrier never resets)",
];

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
    for case in common::conformance()
        .validation_cases
        .iter()
        .filter(|c| !PART_TWO.contains(&c.name.as_str()))
    {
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
