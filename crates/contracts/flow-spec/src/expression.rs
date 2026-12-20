//! flow-spec's expression evaluator: `evalExpression`,
//! `resolveExpressionValue` and `resolveJsonPath`, with JavaScript's
//! coercion, equality and regular expressions.
//!
//! A value is a [`Raw`]: a reference into the state or into an
//! expression's literal, a number or boolean a composition made, or a
//! container a constructor made. Identity is the reference, so
//! `$.review == $.review` holds, as in JavaScript, while two literals or
//! two constructor results are never `==`.
//!
//! Three differences from flow-spec:
//! - **Prototype names.** A path step reads an object's own keys only, so
//!   `$.review.constructor` or `$.x.toString` is undefined. In
//!   JavaScript they are functions, which are truthy. The answer is a
//!   different one, neither stricter nor looser: `not($.x.constructor)`
//!   is true here and false in flow-spec, and `exists($.x.toString)` is
//!   false here and true in flow-spec. (An output schema naming such a
//!   name is refused at load instead: see [`crate::schema`].)
//! - **Regular expressions read characters, not UTF-16 units.** Every
//!   one-character atom (`.`, a class such as `[^a]`, `\S`, `\W`, `\D`)
//!   matches one character, where JavaScript without the `u` flag
//!   matches one UTF-16 unit. So `^.$`, `^[^a]$` and `^\S$` match one
//!   emoji here and not in JavaScript, `^..$` the reverse, and `^.{3}$`
//!   differs on `ab` and an emoji. A surrogate escape (`\ud83d`) matches
//!   only as part of a pair. They differ only on a character beyond the
//!   Basic Multilingual Plane, such as an emoji. (A `\u{…}` escape, read
//!   differently again, is refused: see [`crate::js`].)
//! - **The `js` message.** A `js` expression is refused with
//!   `evalExpression`'s sentence ([`JsNotRun`]) wherever it is met, where
//!   `resolveExpressionValue` throws the shorter `"js" expression kind is
//!   not yet supported`.

use serde_json::{Number, Value};

use crate::js;
use crate::types::{CompareOp, Expression};

/// A value an expression gives.
#[derive(Debug, Clone, PartialEq)]
pub enum Raw<'a> {
    /// JavaScript's `undefined`: a missing path.
    Undefined,
    /// A value in the state or in an expression's literal.
    Ref(&'a Value),
    /// A composition's result.
    Bool(bool),
    /// An array's `length`.
    Number(f64),
    /// What an `array` constructor made; its items keep their identity.
    Array(Vec<Raw<'a>>),
    /// What an `object` constructor made, its fields in sorted order
    /// (see the crate's notes on key order).
    Object(Vec<(String, Raw<'a>)>),
}

impl Raw<'_> {
    /// The value as JSON: `None` for undefined; an object leaves out its
    /// undefined fields and an array writes them as `null`, as
    /// `JSON.stringify` does.
    pub fn to_value(&self) -> Option<Value> {
        match self {
            Raw::Undefined => None,
            Raw::Ref(v) => Some((*v).clone()),
            Raw::Bool(b) => Some(Value::Bool(*b)),
            Raw::Number(n) => Some(number_value(*n)),
            Raw::Array(items) => Some(Value::Array(
                items
                    .iter()
                    .map(|item| item.to_value().unwrap_or(Value::Null))
                    .collect(),
            )),
            Raw::Object(fields) => Some(Value::Object(
                fields
                    .iter()
                    .filter_map(|(k, v)| v.to_value().map(|v| (k.clone(), v)))
                    .collect(),
            )),
        }
    }
}

fn number_value(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        return Value::from(n as i64);
    }
    Number::from_f64(n).map_or(Value::Null, Value::Number)
}

/// A `js` expression, which flow-spec never evaluates.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "\"js\" expression kind is not yet supported — use compare / all / any / not / jsonpath / literal"
)]
pub struct JsNotRun;

/// flow-spec's `evalExpression`: whether the expression holds against
/// `state`.
///
/// # Errors
///
/// [`JsNotRun`] when a `js` expression is reached; `all` and `any` stop
/// before one when their answer is already known.
pub fn eval_expression(expr: &Expression, state: &Value) -> Result<bool, JsNotRun> {
    match expr {
        Expression::Literal { value } => Ok(js::truthy(&Raw::Ref(value))),
        Expression::Jsonpath { path } => Ok(js::truthy(&resolve_json_path(path, state))),
        Expression::Compare { lhs, op, rhs } => eval_compare(lhs, *op, rhs, state),
        Expression::All { exprs } => {
            for sub in exprs {
                if !eval_expression(sub, state)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        Expression::Any { exprs } => {
            for sub in exprs {
                if eval_expression(sub, state)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Expression::Not { expr } => Ok(!eval_expression(expr, state)?),
        Expression::Exists { expr } => Ok(resolve_value(expr, state)? != Raw::Undefined),
        Expression::Object { .. } | Expression::Array { .. } => Ok(true),
        Expression::Js { .. } => Err(JsNotRun),
    }
}

fn eval_compare(
    lhs: &Expression,
    op: CompareOp,
    rhs: &Expression,
    state: &Value,
) -> Result<bool, JsNotRun> {
    let a = resolve_value(lhs, state)?;
    let b = resolve_value(rhs, state)?;
    Ok(match op {
        CompareOp::Eq => js::strict_equals(&a, &b),
        CompareOp::Ne => !js::strict_equals(&a, &b),
        CompareOp::Lt | CompareOp::Le | CompareOp::Gt | CompareOp::Ge => {
            let (x, y) = (js::to_number(&a), js::to_number(&b));
            if x.is_nan() || y.is_nan() {
                return Ok(false);
            }
            match op {
                CompareOp::Lt => x < y,
                CompareOp::Le => x <= y,
                CompareOp::Gt => x > y,
                _ => x >= y,
            }
        }
        CompareOp::In => match &b {
            Raw::Ref(Value::Array(items)) => items
                .iter()
                .any(|item| js::same_value_zero(&a, &Raw::Ref(item))),
            Raw::Array(items) => items.iter().any(|item| js::same_value_zero(&a, item)),
            _ => false,
        },
        CompareOp::Contains | CompareOp::StartsWith | CompareOp::EndsWith => {
            let (Some(x), Some(y)) = (as_str(&a), as_str(&b)) else {
                return Ok(false);
            };
            match op {
                CompareOp::Contains => x.contains(y),
                CompareOp::StartsWith => x.starts_with(y),
                _ => x.ends_with(y),
            }
        }
        CompareOp::Matches => {
            let (Some(text), Some(pattern)) = (as_str(&a), as_str(&b)) else {
                return Ok(false);
            };
            // A pattern from the state that is not a regular expression
            // gives false: the evaluator never fails on data.
            js::regexp(pattern).is_ok_and(|re| re.find(text).is_some())
        }
    })
}

fn as_str<'a>(raw: &Raw<'a>) -> Option<&'a str> {
    match raw {
        Raw::Ref(Value::String(s)) => Some(s),
        _ => None,
    }
}

/// flow-spec's `resolveExpressionValue`: the expression's value, not
/// coerced. The composition kinds give their boolean.
///
/// # Errors
///
/// [`JsNotRun`] when a `js` expression is reached.
pub fn resolve_value<'a>(expr: &'a Expression, state: &'a Value) -> Result<Raw<'a>, JsNotRun> {
    match expr {
        Expression::Literal { value } => Ok(Raw::Ref(value)),
        Expression::Jsonpath { path } => Ok(resolve_json_path(path, state)),
        Expression::Compare { .. }
        | Expression::All { .. }
        | Expression::Any { .. }
        | Expression::Not { .. }
        | Expression::Exists { .. } => eval_expression(expr, state).map(Raw::Bool),
        Expression::Object { fields } => fields
            .iter()
            .map(|(k, sub)| resolve_value(sub, state).map(|v| (k.clone(), v)))
            .collect::<Result<_, _>>()
            .map(Raw::Object),
        Expression::Array { items } => items
            .iter()
            .map(|sub| resolve_value(sub, state))
            .collect::<Result<_, _>>()
            .map(Raw::Array),
        Expression::Js { .. } => Err(JsNotRun),
    }
}

/// flow-spec's `resolveJsonPath`: `$` is the state; `$.a.b` walks own
/// keys of objects and canonical indexes of arrays (`$.repos.0`), and an
/// array's `length`. Anything else is undefined, never an error.
pub fn resolve_json_path<'a>(path: &str, state: &'a Value) -> Raw<'a> {
    if path == "$" {
        return Raw::Ref(state);
    }
    let Some(rest) = path.strip_prefix("$.") else {
        return Raw::Undefined;
    };
    let mut cur = Raw::Ref(state);
    for part in rest.split('.') {
        cur = match cur {
            Raw::Ref(Value::Object(map)) => map.get(part).map_or(Raw::Undefined, Raw::Ref),
            Raw::Ref(Value::Array(items)) => array_step(items, part),
            _ => return Raw::Undefined,
        };
    }
    cur
}

fn array_step<'a>(items: &'a [Value], part: &str) -> Raw<'a> {
    if part == "length" {
        return Raw::Number(items.len() as f64);
    }
    let canonical = part == "0"
        || (!part.is_empty() && !part.starts_with('0') && part.bytes().all(|b| b.is_ascii_digit()));
    if !canonical {
        return Raw::Undefined;
    }
    part.parse::<usize>()
        .ok()
        .and_then(|i| items.get(i))
        .map_or(Raw::Undefined, Raw::Ref)
}
