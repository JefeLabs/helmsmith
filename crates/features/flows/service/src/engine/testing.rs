//! Flows to run in tests, each a `Value` in flow-spec's own shape, and the
//! exits a test reports. For this crate's tests and other crates' (the
//! `test-util` feature).

use chrono::{DateTime, Utc};
use helmsmith_flow_spec::check::check_flow;
use helmsmith_protocol::ids::IntentId;
use serde_json::{json, Value};

use super::{NewRun, StepExit};

/// A time, from its RFC 3339 text.
pub fn t(text: &str) -> DateTime<Utc> {
    helmsmith_kernel::store::fixtures::t(text)
}

/// A `work` flow `demo` of `nodes` and `edges`.
pub fn flow(nodes: Vec<Value>, edges: Vec<Value>) -> Value {
    json!({"id": "demo", "kind": "work", "nodes": nodes, "edges": edges})
}

/// A manual trigger.
pub fn trigger(id: &str) -> Value {
    json!({"id": id, "kind": "trigger", "config": {"kind": "manual"}})
}

/// An agent step: Claude Code as a Builder.
pub fn agent(id: &str) -> Value {
    json!({"id": id, "kind": "agent",
        "config": {"agent": {"id": id, "role": "Builder", "adapter": "claude-code-cli"}}})
}

/// A publish step that pushes and opens a pull request.
pub fn publish(id: &str) -> Value {
    json!({"id": id, "kind": "publish", "config": {"action": "push-and-open-pr"}})
}

/// A step of any kind, with its `config`.
pub fn step_json(id: &str, kind: &str, config: Value) -> Value {
    json!({"id": id, "kind": kind, "config": config})
}

/// A gate of `assertions`: each an expression and its message.
pub fn gate(id: &str, assertions: &[(Value, &str)]) -> Value {
    let assertions: Vec<Value> = assertions
        .iter()
        .map(|(expression, message)| json!({"expression": expression, "message": message}))
        .collect();
    json!({"id": id, "kind": "gate", "config": {"assertions": assertions}})
}

/// A transform of `expression`.
pub fn transform(id: &str, expression: Value) -> Value {
    json!({"id": id, "kind": "transform", "config": {"expression": expression}})
}

/// A sequence edge.
pub fn seq(from: &str, to: &str) -> Value {
    json!({"type": "sequence", "from": from, "to": to})
}

/// A conditional edge.
pub fn cond(from: &str, to: &str, condition: Value) -> Value {
    json!({"type": "conditional", "from": from, "to": to, "condition": condition})
}

/// An error edge for the error names `on`; none is the catch-all.
pub fn error_edge(from: &str, to: &str, on: &[&str]) -> Value {
    if on.is_empty() {
        json!({"type": "error", "from": from, "to": to})
    } else {
        json!({"type": "error", "from": from, "to": to, "on": on})
    }
}

/// A fallback edge.
pub fn fallback(from: &str, to: &str) -> Value {
    json!({"type": "fallback", "from": from, "to": to})
}

/// A reject edge, with its `maxAttempts` and `onMaxAttempts` when given.
pub fn reject(from: &str, to: &str, max: Option<u32>, on_max: Option<Value>) -> Value {
    let mut edge = json!({"type": "reject", "from": from, "to": to});
    if let Some(max) = max {
        edge["maxAttempts"] = json!(max);
    }
    if let Some(on_max) = on_max {
        edge["onMaxAttempts"] = on_max;
    }
    edge
}

/// A `jsonpath` expression.
pub fn path(path: &str) -> Value {
    json!({"kind": "jsonpath", "path": path})
}

/// A `literal` expression.
pub fn lit(value: Value) -> Value {
    json!({"kind": "literal", "value": value})
}

/// A `compare` expression.
pub fn cmp(lhs: Value, op: &str, rhs: Value) -> Value {
    json!({"kind": "compare", "lhs": lhs, "op": op, "rhs": rhs})
}

/// A `js` expression, which no run evaluates.
pub fn js(source: &str) -> Value {
    json!({"kind": "js", "expression": source})
}

/// `step` with one member set (`"output"`, `"policy"`, `"effect"`,
/// `"joinStrategy"`, `"terminal"`, `"input"`, `"tags"`).
pub fn with(mut step: Value, key: &str, value: Value) -> Value {
    step[key] = value;
    step
}

/// `step` with its policy.
pub fn with_policy(step: Value, policy: Value) -> Value {
    with(step, "policy", policy)
}

/// `step` with its output contract.
pub fn with_output(step: Value, output: Value) -> Value {
    with(step, "output", output)
}

/// A success exit with `text`.
pub fn ok(text: &str) -> StepExit {
    StepExit::Success {
        output: text.to_owned(),
    }
}

/// An error exit named `name`.
pub fn err(name: &str) -> StepExit {
    StepExit::Error {
        name: name.to_owned(),
        message: None,
    }
}

/// The run of `flow` the tests begin: its intent's title is "Show
/// applicants' hometowns" and its trigger's output "Do the thing.".
///
/// # Panics
///
/// When `flow` is not a valid flow: a test's own mistake.
pub fn new_run(flow: Value) -> NewRun {
    let checked = match check_flow(&flow, "demo.flow.json") {
        Ok(checked) => checked,
        Err(e) => panic!("the test's flow is not valid: {e}"),
    };
    NewRun {
        intent_id: IntentId::new(),
        goal_id: None,
        flow_id: "demo".into(),
        revision: "r1".into(),
        flow: checked,
        input: json!({"intent": {"title": "Show applicants' hometowns"}}),
        trigger_output: "Do the thing.".into(),
    }
}
