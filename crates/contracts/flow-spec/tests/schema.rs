use helmsmith_flow_spec::schema::{schema_violations, validate_schema_shape, Where};
use serde_json::{json, Value};

#[test]
fn text_lengths_count_utf16_units() {
    // JavaScript counts a text's length in UTF-16 units: an emoji is 2.
    assert_eq!(
        schema_violations(&json!("😀"), &json!({"type": "string", "maxLength": 1})),
        ["$: length 2 is above maxLength 1"]
    );
    assert!(schema_violations(&json!("é"), &json!({"type": "string", "maxLength": 1})).is_empty());
}

#[test]
fn a_whole_float_is_an_integer() {
    let two: Value = serde_json::from_str("2.0").unwrap();
    assert!(schema_violations(&two, &json!({"type": "integer"})).is_empty());
}

#[test]
fn a_pattern_is_an_ecmascript_regular_expression() {
    // Lookbehind: JavaScript takes it, Rust's regex does not.
    assert!(schema_violations(
        &json!("AB"),
        &json!({"type": "string", "pattern": "(?<=A)B"})
    )
    .is_empty());
    assert_eq!(
        schema_violations(&json!("x"), &json!({"pattern": "^ok"})),
        ["$: does not match pattern ^ok"]
    );
}

#[test]
fn an_unsupported_keyword_is_named_with_the_subset() {
    let e = validate_schema_shape(
        &json!({"oneOf": []}),
        &Where::top("fixture").at("flows[0].output.schema"),
    )
    .unwrap_err();
    assert_eq!(
        e.message,
        "fixture: flows[0].output.schema uses unsupported keyword \"oneOf\" — the enforced subset is: \
        type, properties, required, additionalProperties, items, enum, const, minimum, maximum, minLength, maxLength, \
        minItems, maxItems, pattern"
    );
    assert_eq!(e.path, "flows[0].output.schema");
}

#[test]
fn own_keys_only() {
    // flow-spec's `in` would also see Object.prototype's names.
    assert_eq!(
        schema_violations(&json!({}), &json!({"required": ["toString"]})),
        ["$.toString: required property is missing"]
    );
}

#[test]
fn a_shape_error_names_the_place_under_the_schema() {
    let at = Where::top("fixture").at("flows[0].output.schema");
    let e =
        validate_schema_shape(&json!({"properties": {"a": {"type": "text"}}}), &at).unwrap_err();
    assert_eq!(e.path, "flows[0].output.schema.properties.a.type");
    assert_eq!(
        e.message,
        "fixture: flows[0].output.schema.properties.a.type must be one of string, number, integer, \
        boolean, object, array, null (or an array of them) — got \"text\""
    );
    let e = validate_schema_shape(&json!({"pattern": "("}), &at).unwrap_err();
    assert!(
        e.message.starts_with(
            "fixture: flows[0].output.schema.pattern is not a valid regular expression: "
        ),
        "{}",
        e.message
    );
    assert!(validate_schema_shape(&json!({}), &at).is_ok());
}

#[test]
fn every_violation_is_listed_with_its_place() {
    let schema = json!({
        "type": "object", "required": ["a", "b"], "additionalProperties": false,
        "properties": {"a": {"type": "array", "minItems": 2, "items": {"enum": [1, 2]}}, "n": {"minimum": 3}}
    });
    assert_eq!(
        schema_violations(&json!({"a": [3], "n": 1.5, "z": null}), &schema),
        [
            "$.b: required property is missing",
            "$.a: 1 item(s) is below minItems 2",
            "$.a[0]: value is not one of the enum alternatives",
            "$.n: 1.5 is below minimum 3",
            "$.z: property is not declared in the schema",
        ]
    );
}

#[test]
fn a_brace_escape_in_a_schema_pattern_is_refused_at_load() {
    let at = Where::top("fixture").at("flows[0].output.schema");
    for pattern in ["\\u{41}", "[\\u{41}]", "^\\u{41}$"] {
        let e =
            validate_schema_shape(&json!({"type": "string", "pattern": pattern}), &at).unwrap_err();
        assert_eq!(e.path, "flows[0].output.schema.pattern", "{pattern}");
        assert!(
            e.message.starts_with(
                "fixture: flows[0].output.schema.pattern is not a valid regular expression: "
            ) && e.message.contains("\\u{"),
            "{pattern}: {}",
            e.message
        );
    }
}
