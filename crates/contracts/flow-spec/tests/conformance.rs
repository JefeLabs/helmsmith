//! flow-spec's conformance fixtures, replayed.

mod common;

use helmsmith_flow_spec::expression::{eval_expression, resolve_value};
use helmsmith_flow_spec::schema::schema_violations;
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
