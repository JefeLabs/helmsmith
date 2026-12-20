//! flow-spec's JSON Schema subset for output contracts:
//! `validateSchemaShape`, the load-time gate that refuses a schema using
//! anything outside the subset, and `schemaViolations`, the check of a
//! value that never fails on data.
//!
//! As in JavaScript, a text's length counts UTF-16 units (an emoji is 2),
//! `integer` is a number with no fraction (`2.0` is one) and equality
//! compares numbers by value.
//!
//! Two differences from flow-spec, both stricter for a schema that
//! passed [`validate_schema_shape`]. flow-spec's `in` also sees the names
//! every object inherits from `Object.prototype` (`constructor`,
//! `toString`, `__proto__` and the rest), so for it `required:
//! ["toString"]` holds of `{}`, and a missing property named
//! `constructor` is a function. (On an unchecked schema naming
//! `constructor` in `properties`, [`schema_violations`] can still be
//! looser than flow-spec.)
//! - **A schema naming one of them** in `properties` or `required`, at
//!   any depth, is refused at load. flow-spec takes it.
//! - **`additionalProperties: false`** looks at an object's own keys
//!   against the declared ones, so an undeclared own `constructor` is a
//!   violation here and none in flow-spec.
//!
//! A `pattern` is compiled by [`crate::js::regexp`], with the differences
//! its module and [`crate::expression`] name.

use std::fmt;

use serde_json::{Map, Value};

use crate::error::CatalogError;
use crate::js;

/// The keywords flow-spec's subset enforces, in its order.
pub const SUPPORTED_KEYWORDS: [&str; 14] = [
    "type",
    "properties",
    "required",
    "additionalProperties",
    "items",
    "enum",
    "const",
    "minimum",
    "maximum",
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
    "pattern",
];

/// The names every JavaScript object inherits:
/// `Object.getOwnPropertyNames(Object.prototype)`. flow-spec's `in` finds
/// them on any object, so a schema naming one is refused.
const PROTOTYPE_NAMES: [&str; 12] = [
    "constructor",
    "__defineGetter__",
    "__defineSetter__",
    "hasOwnProperty",
    "__lookupGetter__",
    "__lookupSetter__",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toString",
    "valueOf",
    "__proto__",
    "toLocaleString",
];

/// The refusal of a schema naming one of [`PROTOTYPE_NAMES`], at its
/// place.
fn inherited(at: &Where, name: &str) -> CatalogError {
    at.error_colon(&format!(
        "\"{name}\" is a name every JavaScript object already has, so Helmsmith cannot check \
         it reliably: give the field another name."
    ))
}

const JSON_TYPES: [&str; 7] = [
    "string", "number", "integer", "boolean", "object", "array", "null",
];

/// The place the validator is checking: the caller's label and a path
/// written as flow-spec writes it (`flows[0].nodes[2].config`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Where {
    pub label: String,
    pub path: String,
}

impl Where {
    /// The catalog's top: the label alone.
    pub fn top(label: &str) -> Where {
        Where {
            label: label.to_owned(),
            path: String::new(),
        }
    }

    /// One object key further: `.k`.
    pub fn key(&self, k: &str) -> Where {
        self.at(&format!(".{k}"))
    }

    /// One array index further: `[i]`.
    pub fn index(&self, i: usize) -> Where {
        self.at(&format!("[{i}]"))
    }

    /// `s` added as it is: `flows[0]`, `["cheap"]`.
    pub fn at(&self, s: &str) -> Where {
        Where {
            label: self.label.clone(),
            path: format!("{}{s}", self.path),
        }
    }

    /// An error at this place: `{label}: {path} {rest}`.
    pub fn error(&self, rest: &str) -> CatalogError {
        CatalogError::new(self.path.clone(), format!("{self} {rest}"))
    }

    /// An error about this place as a whole: `{label}: {path}: {rest}`,
    /// or `{label}: {rest}` at the top.
    pub fn error_colon(&self, rest: &str) -> CatalogError {
        CatalogError::new(self.path.clone(), format!("{self}: {rest}"))
    }
}

impl fmt::Display for Where {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            f.write_str(&self.label)
        } else {
            write!(f, "{}: {}", self.label, self.path)
        }
    }
}

/// flow-spec's `validateSchemaShape`: whether `value` is a schema the
/// subset fully enforces. The empty schema `{}` is one.
///
/// # Errors
///
/// The first construct outside the subset, at its place.
pub fn validate_schema_shape(value: &Value, at: &Where) -> Result<(), CatalogError> {
    let Value::Object(schema) = value else {
        return Err(at.error("must be a schema object"));
    };
    for key in schema.keys() {
        if !SUPPORTED_KEYWORDS.contains(&key.as_str()) {
            return Err(at.error(&format!(
                "uses unsupported keyword \"{key}\" — the enforced subset is: {}",
                SUPPORTED_KEYWORDS.join(", ")
            )));
        }
    }
    if let Some(t) = schema.get("type") {
        let types = match t {
            Value::Array(items) => items.iter().collect(),
            one => vec![one],
        };
        for t in types {
            if !t.as_str().is_some_and(|t| JSON_TYPES.contains(&t)) {
                return Err(at.key("type").error(&format!(
                    "must be one of {} (or an array of them) — got {}",
                    JSON_TYPES.join(", "),
                    js::js_stringify(Some(t))
                )));
            }
        }
    }
    if let Some(properties) = schema.get("properties") {
        let Value::Object(properties) = properties else {
            return Err(at
                .key("properties")
                .error("must be an object of name → schema"));
        };
        for (k, sub) in properties {
            let at = at.key("properties").key(k);
            if PROTOTYPE_NAMES.contains(&k.as_str()) {
                return Err(inherited(&at, k));
            }
            validate_schema_shape(sub, &at)?;
        }
    }
    validate_scalars(schema, at)
}

/// The rest of `validateSchemaShape`, from `required` on.
fn validate_scalars(schema: &Map<String, Value>, at: &Where) -> Result<(), CatalogError> {
    if let Some(required) = schema.get("required") {
        let names = required
            .as_array()
            .is_some_and(|r| r.iter().all(Value::is_string));
        if !names {
            return Err(at
                .key("required")
                .error("must be an array of property names"));
        }
        let names = required.as_array().into_iter().flatten();
        for (i, name) in names.filter_map(Value::as_str).enumerate() {
            if PROTOTYPE_NAMES.contains(&name) {
                return Err(inherited(&at.key("required").index(i), name));
            }
        }
    }
    if schema
        .get("additionalProperties")
        .is_some_and(|a| !a.is_boolean())
    {
        return Err(at.key("additionalProperties").error(
            "must be a boolean in the enforced subset (schema-valued additionalProperties is not supported)",
        ));
    }
    if let Some(items) = schema.get("items") {
        validate_schema_shape(items, &at.key("items"))?;
    }
    if schema.get("enum").is_some_and(|e| !e.is_array()) {
        return Err(at.key("enum").error("must be an array"));
    }
    for bound in [
        "minimum",
        "maximum",
        "minLength",
        "maxLength",
        "minItems",
        "maxItems",
    ] {
        if schema.get(bound).is_some_and(|b| !b.is_number()) {
            return Err(at.key(bound).error("must be a number"));
        }
    }
    if let Some(pattern) = schema.get("pattern") {
        let Some(pattern) = pattern.as_str() else {
            return Err(at.key("pattern").error("must be a string"));
        };
        if let Err(e) = js::regexp(pattern) {
            return Err(at
                .key("pattern")
                .error(&format!("is not a valid regular expression: {e}")));
        }
    }
    Ok(())
}

/// flow-spec's `schemaViolations`: every way `value` breaks `schema`, each
/// a located sentence (`$.score: expected number, got string`); empty
/// when it conforms. The schema is taken to have passed
/// [`validate_schema_shape`].
pub fn schema_violations(value: &Value, schema: &Value) -> Vec<String> {
    let mut issues = Vec::new();
    violations(value, schema, "$", &mut issues);
    issues
}

fn violations(value: &Value, schema: &Value, path: &str, issues: &mut Vec<String>) {
    let Value::Object(s) = schema else {
        return;
    };
    if let Some(t) = s.get("type") {
        let types: Vec<&Value> = match t {
            Value::Array(items) => items.iter().collect(),
            one => vec![one],
        };
        if !types
            .iter()
            .any(|t| t.as_str().is_some_and(|t| matches_type(value, t)))
        {
            let names: Vec<String> = types.iter().map(|t| join_item(t)).collect();
            issues.push(format!(
                "{path}: expected {}, got {}",
                names.join(" | "),
                describe(value)
            ));
            // A wrong type makes the deeper checks noise.
            return;
        }
    }
    if let Some(alternatives) = s.get("enum") {
        // A schema that passed the shape gate has an array here.
        let found = alternatives
            .as_array()
            .is_some_and(|a| a.iter().any(|e| deep_equal(value, e)));
        if !found {
            issues.push(format!("{path}: value is not one of the enum alternatives"));
        }
    }
    if s.get("const").is_some_and(|c| !deep_equal(value, c)) {
        issues.push(format!("{path}: value does not equal the declared const"));
    }
    match value {
        Value::Number(n) => number_violations(n.as_f64().unwrap_or(f64::NAN), s, path, issues),
        Value::String(text) => string_violations(text, s, path, issues),
        Value::Array(items) => array_violations(items, s, path, issues),
        Value::Object(obj) => object_violations(obj, s, path, issues),
        Value::Null | Value::Bool(_) => {}
    }
}

fn bound(s: &Map<String, Value>, key: &str) -> Option<f64> {
    s.get(key).and_then(Value::as_f64)
}

fn number_violations(n: f64, s: &Map<String, Value>, path: &str, issues: &mut Vec<String>) {
    let shown = js::number_to_string(n);
    if let Some(min) = bound(s, "minimum").filter(|min| n < *min) {
        let min = js::number_to_string(min);
        issues.push(format!("{path}: {shown} is below minimum {min}"));
    }
    if let Some(max) = bound(s, "maximum").filter(|max| n > *max) {
        let max = js::number_to_string(max);
        issues.push(format!("{path}: {shown} is above maximum {max}"));
    }
}

fn string_violations(text: &str, s: &Map<String, Value>, path: &str, issues: &mut Vec<String>) {
    let units = text.encode_utf16().count();
    let length = units as f64;
    if let Some(min) = bound(s, "minLength").filter(|min| length < *min) {
        let min = js::number_to_string(min);
        issues.push(format!("{path}: length {units} is below minLength {min}"));
    }
    if let Some(max) = bound(s, "maxLength").filter(|max| length > *max) {
        let max = js::number_to_string(max);
        issues.push(format!("{path}: length {units} is above maxLength {max}"));
    }
    if let Some(pattern) = s.get("pattern").and_then(Value::as_str) {
        // A pattern that does not compile came from unchecked input:
        // never fail on data.
        if let Ok(re) = js::regexp(pattern) {
            if re.find(text).is_none() {
                issues.push(format!("{path}: does not match pattern {pattern}"));
            }
        }
    }
}

fn array_violations(items: &[Value], s: &Map<String, Value>, path: &str, issues: &mut Vec<String>) {
    let count = items.len();
    let length = count as f64;
    if let Some(min) = bound(s, "minItems").filter(|min| length < *min) {
        let min = js::number_to_string(min);
        issues.push(format!("{path}: {count} item(s) is below minItems {min}"));
    }
    if let Some(max) = bound(s, "maxItems").filter(|max| length > *max) {
        let max = js::number_to_string(max);
        issues.push(format!("{path}: {count} item(s) is above maxItems {max}"));
    }
    if let Some(item_schema) = s.get("items") {
        for (i, item) in items.iter().enumerate() {
            violations(item, item_schema, &format!("{path}[{i}]"), issues);
        }
    }
}

fn object_violations(
    obj: &Map<String, Value>,
    s: &Map<String, Value>,
    path: &str,
    issues: &mut Vec<String>,
) {
    let empty = Map::new();
    let props = s
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    if let Some(required) = s.get("required").and_then(Value::as_array) {
        for req in required {
            let name = js::value_to_js_string(req);
            if !obj.contains_key(&name) {
                issues.push(format!("{path}.{name}: required property is missing"));
            }
        }
    }
    for (k, sub) in props {
        if let Some(v) = obj.get(k) {
            violations(v, sub, &format!("{path}.{k}"), issues);
        }
    }
    if s.get("additionalProperties") == Some(&Value::Bool(false)) {
        for k in obj.keys() {
            if !props.contains_key(k) {
                issues.push(format!(
                    "{path}.{k}: property is not declared in the schema"
                ));
            }
        }
    }
}

/// One item as `Array.prototype.join` writes it: null is empty.
fn join_item(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        other => js::value_to_js_string(other),
    }
}

fn matches_type(value: &Value, t: &str) -> bool {
    match t {
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value
            .as_f64()
            .is_some_and(|n| n.is_finite() && n.fract() == 0.0),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        "null" => value.is_null(),
        _ => false,
    }
}

fn describe(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Array(_) => "array",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Object(_) => "object",
    }
}

/// flow-spec's `deepEqual`, with numbers compared as `f64` (NaN is never
/// equal).
fn deep_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| deep_equal(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| deep_equal(v, w)))
        }
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::String(x), Value::String(y)) => x == y,
        _ => false,
    }
}
