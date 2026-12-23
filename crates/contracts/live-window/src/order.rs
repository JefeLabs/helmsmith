//! The order of a rows window.

use std::cmp::Ordering;

use helmsmith_protocol::live::{LiveField, LiveFieldType, OrderKey};
use serde_json::Value;

/// Compares two rows (key first, then the declaration's fields) by `order`:
/// enum values by their declared position, text by characters, numbers by
/// value, times as their RFC 3339 text (the daemon writes them all in UTC, in
/// one form, which sorts as the times do), `false` before `true`, and nulls
/// last whichever the direction; then by key.
pub fn compare(fields: &[LiveField], order: &[OrderKey], a: &[Value], b: &[Value]) -> Ordering {
    for key in order {
        let Some(at) = fields.iter().position(|f| f.key == key.field) else {
            continue;
        };
        let field = &fields[at];
        let (x, y) = (a.get(at + 1), b.get(at + 1));
        let found = match (is_null(x), is_null(y)) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => {
                let found = compare_values(field, x, y);
                if key.descending {
                    found.reverse()
                } else {
                    found
                }
            }
        };
        if found != Ordering::Equal {
            return found;
        }
    }
    compare_keys(a.first(), b.first())
}

fn is_null(value: Option<&Value>) -> bool {
    value.is_none_or(Value::is_null)
}

fn compare_values(field: &LiveField, x: Option<&Value>, y: Option<&Value>) -> Ordering {
    let (Some(x), Some(y)) = (x, y) else {
        return Ordering::Equal;
    };
    match field.kind {
        LiveFieldType::Enum => {
            let position = |v: &Value| {
                v.as_str()
                    .and_then(|s| field.values.iter().position(|e| e.value == s))
                    .unwrap_or(field.values.len())
            };
            position(x)
                .cmp(&position(y))
                .then_with(|| compare_plain(x, y))
        }
        _ => compare_plain(x, y),
    }
}

/// Numbers by value, booleans `false` first, text by characters; values of
/// different kinds in that order.
fn compare_plain(x: &Value, y: &Value) -> Ordering {
    match (x, y) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap_or(0.0), y.as_f64().unwrap_or(0.0));
            x.total_cmp(&y)
        }
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::String(x), Value::String(y)) => x.cmp(y),
        _ => rank(x).cmp(&rank(y)),
    }
}

fn rank(value: &Value) -> u8 {
    match value {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Number(_) => 2,
        Value::String(_) => 3,
        Value::Array(_) => 4,
        Value::Object(_) => 5,
    }
}

fn compare_keys(a: Option<&Value>, b: Option<&Value>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => compare_plain(a, b),
        (a, b) => a.is_some().cmp(&b.is_some()),
    }
}
