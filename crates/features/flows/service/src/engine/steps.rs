//! The steps the engine runs itself, as harness-core's executors run them:
//! a gate's assertions, a transform's value, and a step's input mapping.
//! Each reads the run's state as flow-spec's expressions bind against it.

use helmsmith_flow_spec::expression::{eval_expression, resolve_value, JsNotRun, Raw};
use helmsmith_flow_spec::js::js_stringify;
use helmsmith_flow_spec::run::{FlowRunState, RejectionPayload};
use helmsmith_flow_spec::{Assertion, Expression, StepInput};
use serde_json::{json, Map, Value};

/// Runs `f` on the state as JSON, as expressions bind against it. The
/// large parts (the input, the steps' outputs, the output) are moved into
/// the JSON and back rather than copied.
pub(crate) fn with_state_value<R>(state: &mut FlowRunState, f: impl FnOnce(&Value) -> R) -> R {
    let input = std::mem::take(&mut state.input);
    let nodes = std::mem::take(&mut state.nodes);
    let output = std::mem::take(&mut state.output);
    let mut value = state.to_value();
    if let Value::Object(map) = &mut value {
        map.insert("input".to_owned(), input);
        map.insert("nodes".to_owned(), Value::Object(nodes));
        map.insert("output".to_owned(), Value::String(output));
    }
    let answer = f(&value);
    if let Value::Object(mut map) = value {
        state.input = map.remove("input").unwrap_or(Value::Null);
        if let Some(Value::Object(nodes)) = map.remove("nodes") {
            state.nodes = nodes;
        }
        if let Some(Value::String(output)) = map.remove("output") {
            state.output = output;
        }
    }
    answer
}

/// A value as a step's text: a string as it is, anything else as
/// `JSON.stringify` writes it (`undefined` for an undefined value).
pub(crate) fn text_of(raw: &Raw<'_>) -> String {
    match raw {
        Raw::Ref(Value::String(s)) => s.clone(),
        other => js_stringify(other.to_value().as_ref()),
    }
}

/// A gate's verdict: `None` when every assertion holds, else the
/// rejection (its `attempt` is `attempts + 1`).
///
/// # Errors
///
/// [`JsNotRun`] when an assertion is a `js` expression.
pub(crate) fn gate(
    assertions: &[Assertion],
    attempts: f64,
    state: &Value,
) -> Result<Option<RejectionPayload>, JsNotRun> {
    let mut failed: Vec<&Assertion> = Vec::new();
    for assertion in assertions {
        if !eval_expression(&assertion.expression, state)? {
            failed.push(assertion);
        }
    }
    if failed.is_empty() {
        return Ok(None);
    }
    let reason = failed
        .iter()
        .map(|a| a.message.as_str())
        .collect::<Vec<_>>()
        .join("; ");
    let findings: Vec<Value> = failed
        .iter()
        .map(|a| json!({"message": a.message, "expression": a.expression}))
        .collect();
    Ok(Some(RejectionPayload {
        reason,
        steering: None,
        findings: Some(Value::Array(findings)),
        attempt: attempts + 1.0,
    }))
}

/// A transform's output: its expression's value as text.
///
/// # Errors
///
/// [`JsNotRun`] when the expression is, or holds, a `js` expression.
pub(crate) fn transform(expression: &Expression, state: &Value) -> Result<String, JsNotRun> {
    Ok(text_of(&resolve_value(expression, state)?))
}

/// A step's input from its mapping: one expression's value (a string as
/// it is, else its JSON, and nothing for an undefined value), or the named
/// fields' object as JSON.
///
/// # Errors
///
/// [`JsNotRun`] when a mapping's expression is, or holds, a `js`
/// expression.
pub(crate) fn input(mapping: &StepInput, state: &Value) -> Result<String, JsNotRun> {
    match mapping {
        StepInput::One(expression) => {
            let raw = resolve_value(expression, state)?;
            Ok(match raw {
                Raw::Undefined => String::new(),
                other => text_of(&other),
            })
        }
        StepInput::Named(fields) => {
            let mut object = Map::new();
            for (name, expression) in fields {
                if let Some(value) = resolve_value(expression, state)?.to_value() {
                    object.insert(name.clone(), value);
                }
            }
            Ok(js_stringify(Some(&Value::Object(object))))
        }
    }
}
