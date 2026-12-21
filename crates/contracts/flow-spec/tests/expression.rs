mod common;

use common::{arr, cmp, lit, path};
use helmsmith_flow_spec::expression::{eval_expression, resolve_json_path, JsNotRun, Raw};
use helmsmith_flow_spec::CompareOp::{Eq, Ge, Gt, In, Matches};
use helmsmith_flow_spec::Expression;
use serde_json::json;

#[test]
fn equality_is_strict_and_objects_compare_by_identity() {
    let s = json!({"review": {"score": 0.9}, "a": 1, "b": 1.0, "x": {"k": 1}, "list": [{"k": 1}]});
    assert_eq!(
        eval_expression(&cmp(path("$.review"), Eq, path("$.review")), &s),
        Ok(true)
    );
    assert_eq!(
        eval_expression(&cmp(path("$.review"), Eq, lit(json!({"score": 0.9}))), &s),
        Ok(false)
    );
    assert_eq!(
        eval_expression(&cmp(path("$.a"), Eq, path("$.b")), &s),
        Ok(true)
    );
    assert_eq!(
        eval_expression(&cmp(path("$.x"), In, arr(vec![path("$.x")])), &s),
        Ok(true)
    );
    assert_eq!(
        eval_expression(&cmp(lit(json!({"k": 1})), In, path("$.list")), &s),
        Ok(false)
    );
}

#[test]
fn a_path_reads_own_keys_indexes_and_an_array_s_length() {
    // JavaScript reads an array's length, so a gate on it must too.
    let s = json!({"repos": ["shop-api", "shop-web"], "output": "hello", "review": {"score": 0.9}});
    assert_eq!(
        eval_expression(&cmp(path("$.repos.length"), Gt, lit(json!(1))), &s),
        Ok(true)
    );
    assert!(matches!(
        resolve_json_path("$.repos.01", &s),
        Raw::Undefined
    ));
    assert!(matches!(
        resolve_json_path("$.output.length", &s),
        Raw::Undefined
    ));
    assert!(matches!(
        resolve_json_path("$.review.constructor", &s),
        Raw::Undefined
    ));
}

#[test]
fn matches_uses_ecmascript_regular_expressions() {
    // Lookbehind and back-references: JavaScript takes them, Rust's regex does not.
    let s = json!({"t": "AB", "u": "aa", "bad": "("});
    assert_eq!(
        eval_expression(&cmp(path("$.t"), Matches, lit(json!("(?<=A)B"))), &s),
        Ok(true)
    );
    assert_eq!(
        eval_expression(&cmp(path("$.u"), Matches, lit(json!("(a)\\1"))), &s),
        Ok(true)
    );
    assert_eq!(
        eval_expression(&cmp(path("$.t"), Matches, path("$.bad")), &s),
        Ok(false)
    );
}

#[test]
fn a_brace_escape_from_the_state_never_matches() {
    // JavaScript without the u flag reads `\u{41}` as "u" 41 times and
    // regress as "A": a pattern from the state in that form gives false.
    let s = json!({"a": "A", "u": "u", "p": "\\u{41}", "c": "[\\u{41}]"});
    for (text, pattern) in [("$.a", "$.p"), ("$.a", "$.c"), ("$.u", "$.c")] {
        assert_eq!(
            eval_expression(&cmp(path(text), Matches, path(pattern)), &s),
            Ok(false),
            "{text} {pattern}"
        );
    }
}

#[test]
fn numbers_in_text_compare_as_javascript_reads_them() {
    // Text read as a number exactly as JavaScript's Number() reads it.
    let s = json!({"padded": "  10 ", "nbsp": "\u{a0}10", "nel": "\u{85}10", "hex": "0x10", "inf": "inf"});
    assert_eq!(
        eval_expression(&cmp(path("$.padded"), Ge, lit(json!(10))), &s),
        Ok(true)
    );
    assert_eq!(
        eval_expression(&cmp(path("$.nbsp"), Ge, lit(json!(10))), &s),
        Ok(true)
    );
    assert_eq!(
        eval_expression(&cmp(path("$.nel"), Ge, lit(json!(10))), &s),
        Ok(false)
    );
    assert_eq!(
        eval_expression(&cmp(path("$.hex"), Eq, lit(json!(16))), &s),
        Ok(false)
    ); // == never coerces
    assert_eq!(
        eval_expression(&cmp(path("$.hex"), Ge, lit(json!(16))), &s),
        Ok(true)
    );
    assert_eq!(
        eval_expression(&cmp(path("$.inf"), Gt, lit(json!(0))), &s),
        Ok(false)
    );
}

#[test]
fn js_is_refused_not_evaluated() {
    let js: Expression =
        serde_json::from_value(json!({"kind": "js", "expression": "true"})).unwrap();
    assert_eq!(eval_expression(&js, &json!({})), Err(JsNotRun));
    assert_eq!(
        JsNotRun.to_string(),
        "\"js\" expression kind is not yet supported — use compare / all / any / not / jsonpath / literal"
    );
}

#[test]
fn a_constructed_array_reads_as_a_number_as_javascript_reads_it() {
    // Number([null]) is 0 in JavaScript.
    let s = json!({"n": null});
    assert_eq!(
        eval_expression(&cmp(arr(vec![lit(json!(null))]), Ge, lit(json!(0))), &s),
        Ok(true)
    );
    assert_eq!(
        eval_expression(&cmp(arr(vec![path("$.n")]), Ge, lit(json!(0))), &s),
        Ok(true)
    );
    assert_eq!(
        eval_expression(&cmp(arr(vec![lit(json!(" 7 "))]), Ge, lit(json!(7))), &s),
        Ok(true)
    );
}
