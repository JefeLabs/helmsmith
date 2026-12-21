//! Helpers for the integration tests: flow-spec's conformance fixtures,
//! read from the file flow-spec generates, and small builders of flows
//! and expressions.
#![allow(dead_code)]

use serde::Deserialize;
use serde_json::{json, Value};

/// flow-spec's four conformance fixture sets, as `pnpm conformance`
/// writes them.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Conformance {
    pub expression_cases: Vec<ExpressionCase>,
    pub validation_cases: Vec<ValidationCase>,
    pub schema_cases: Vec<SchemaCase>,
    pub unsupported_cases: Vec<UnsupportedCase>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ExpressionCase {
    pub name: String,
    pub expr: Value,
    pub state: Value,
    pub expected: bool,
    /// A present `null` is `Some(Value::Null)`.
    #[serde(default, deserialize_with = "present")]
    pub expected_value: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ValidationCase {
    pub name: String,
    pub catalog: Value,
    pub valid: bool,
    #[serde(default)]
    pub error_includes: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SchemaCase {
    pub name: String,
    pub schema: Value,
    pub value: Value,
    pub valid: bool,
    #[serde(default)]
    pub violation_includes: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct UnsupportedCase {
    pub name: String,
    pub flow: Value,
    pub expected_features: Vec<String>,
}

fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

/// The conformance fixtures, from flow-spec's `schema/conformance.json`.
pub fn conformance() -> Conformance {
    serde_json::from_str(include_str!(
        "../../../../../platform/harness/flow-spec/schema/conformance.json"
    ))
    .unwrap_or_else(|e| panic!("reading flow-spec's conformance.json: {e}"))
}

/// JSON equality with every number compared as an `f64`, as JavaScript
/// compares them.
pub fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| json_eq(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w)))
        }
        _ => a == b,
    }
}

/// flow-spec's `VALID_FLOW`: trigger "t" (manual), transform "a"
/// (literal 1), t -> a.
pub fn demo() -> Value {
    json!({
        "id": "demo",
        "nodes": [
            {"id": "t", "kind": "trigger", "config": {"kind": "manual"}},
            {"id": "a", "kind": "transform", "config": {"expression": {"kind": "literal", "value": 1}}}
        ],
        "edges": [{"from": "t", "to": "a", "type": "sequence"}]
    })
}

/// `value` with the place `pointer` names set to `new`; the place's parent
/// must exist.
pub fn with(mut value: Value, pointer: &str, new: Value) -> Value {
    let (parent, last) = pointer
        .rsplit_once('/')
        .unwrap_or_else(|| panic!("{pointer} is not a JSON pointer"));
    let target = value
        .pointer_mut(parent)
        .unwrap_or_else(|| panic!("{parent} is not in the value"));
    match target {
        Value::Object(map) => {
            map.insert(last.to_owned(), new);
        }
        Value::Array(items) => {
            let i: usize = last
                .parse()
                .unwrap_or_else(|e| panic!("{last} is not an index: {e}"));
            items[i] = new;
        }
        other => panic!("{parent} holds {other}, not an object or array"),
    }
    value
}

/// `demo()` with node "a" an agent step holding `agent`.
pub fn agent_flow(agent: Value) -> Value {
    with(
        demo(),
        "/nodes/1",
        json!({"id": "a", "kind": "agent", "config": {"agent": agent}}),
    )
}

/// A `jsonpath` expression.
pub fn path(p: &str) -> helmsmith_flow_spec::Expression {
    helmsmith_flow_spec::Expression::Jsonpath { path: p.to_owned() }
}

/// A `literal` expression.
pub fn lit(value: Value) -> helmsmith_flow_spec::Expression {
    helmsmith_flow_spec::Expression::Literal { value }
}

/// A `compare` expression.
pub fn cmp(
    lhs: helmsmith_flow_spec::Expression,
    op: helmsmith_flow_spec::CompareOp,
    rhs: helmsmith_flow_spec::Expression,
) -> helmsmith_flow_spec::Expression {
    helmsmith_flow_spec::Expression::Compare {
        lhs: Box::new(lhs),
        op,
        rhs: Box::new(rhs),
    }
}

/// An `array` constructor.
pub fn arr(items: Vec<helmsmith_flow_spec::Expression>) -> helmsmith_flow_spec::Expression {
    helmsmith_flow_spec::Expression::Array { items }
}

/// A flow of `n` steps in a line: trigger "s0" (manual), then transforms
/// "s1" to "s{n-1}" (literal 1), each joined to the next by a sequence
/// edge. With `join`, the last step declares that join strategy.
pub fn chain(n: usize, join: Option<&str>) -> Value {
    let mut nodes = vec![json!({"id": "s0", "kind": "trigger", "config": {"kind": "manual"}})];
    nodes.extend((1..n).map(|i| {
        json!({"id": format!("s{i}"), "kind": "transform",
            "config": {"expression": {"kind": "literal", "value": 1}}})
    }));
    if let (Some(join), Some(last)) = (join, nodes.last_mut()) {
        last["joinStrategy"] = json!(join);
    }
    let edges: Vec<Value> = (1..n)
        .map(|i| json!({"from": format!("s{}", i - 1), "to": format!("s{i}"), "type": "sequence"}))
        .collect();
    json!({"id": "long", "nodes": nodes, "edges": edges})
}

/// A flow of 150 steps with `n` sequence edges, each from a step to a
/// later one: s0 to every other step first, then s1 to every later one,
/// and so on (at most 11,175).
pub fn wide(n: usize) -> Value {
    let mut flow = chain(150, None);
    let edges: Vec<Value> = (0..150)
        .flat_map(|i| ((i + 1)..150).map(move |j| (i, j)))
        .take(n)
        .map(|(i, j)| json!({"from": format!("s{i}"), "to": format!("s{j}"), "type": "sequence"}))
        .collect();
    flow["edges"] = Value::Array(edges);
    flow
}
