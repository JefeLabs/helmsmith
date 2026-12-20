//! The validator's checks of an expression and of a schedule's cron.

use serde_json::Value;

use super::{get, non_empty_str, object_like, stringify};
use crate::error::CatalogError;
use crate::js;
use crate::schema::Where;

const COMPARE_OPS: [&str; 11] = [
    "==",
    "!=",
    "<",
    "<=",
    ">",
    ">=",
    "in",
    "contains",
    "startsWith",
    "endsWith",
    "matches",
];

/// flow-spec's `validateExpression`. `None` is a missing expression.
pub(super) fn validate_expression(value: Option<&Value>, at: &Where) -> Result<(), CatalogError> {
    let Some(e) = value.filter(|v| object_like(Some(v))) else {
        return Err(at.error("must be an Expression object"));
    };
    let kind = get(e, "kind");
    match kind.and_then(Value::as_str) {
        Some("jsonpath") => jsonpath(e, at),
        Some("js") => match non_empty_str(get(e, "expression")) {
            Some(_) => Ok(()),
            None => Err(at.key("expression").error("must be a non-empty string")),
        },
        Some("literal") => {
            if e.as_object().is_some_and(|o| o.contains_key("value")) {
                Ok(())
            } else {
                Err(at.key("value").error("is required"))
            }
        }
        Some("compare") => compare(e, at),
        Some("all" | "any") => list(get(e, "exprs"), &at.key("exprs")),
        Some("not" | "exists") => validate_expression(get(e, "expr"), &at.key("expr")),
        Some("object") => {
            let Some(Value::Object(fields)) = get(e, "fields") else {
                return Err(at
                    .key("fields")
                    .error("must be an object of name → Expression"));
            };
            for (k, sub) in fields {
                validate_expression(Some(sub), &at.key("fields").key(k))?;
            }
            Ok(())
        }
        Some("array") => list(get(e, "items"), &at.key("items")),
        _ => Err(at.key("kind").error(&format!(
            "must be one of: jsonpath, js, literal, compare, all, any, not, exists, object, array (got {})",
            stringify(kind)
        ))),
    }
}

/// `exprs` or `items`: an array, each an expression.
fn list(value: Option<&Value>, at: &Where) -> Result<(), CatalogError> {
    let Some(Value::Array(items)) = value else {
        return Err(at.error("must be an array"));
    };
    for (i, sub) in items.iter().enumerate() {
        validate_expression(Some(sub), &at.index(i))?;
    }
    Ok(())
}

/// A path's syntax, checked at load: `$`, or `$.` and segments none of
/// which is empty.
fn jsonpath(e: &Value, at: &Where) -> Result<(), CatalogError> {
    let Some(path) = non_empty_str(get(e, "path")) else {
        return Err(at.key("path").error("must be a non-empty string"));
    };
    if path == "$" {
        return Ok(());
    }
    let quoted = stringify(get(e, "path"));
    let Some(rest) = path.strip_prefix("$.") else {
        return Err(at
            .key("path")
            .error(&format!("must be '$' or start with '$.' (got {quoted})")));
    };
    if rest.split('.').any(str::is_empty) {
        return Err(at
            .key("path")
            .error(&format!("must not contain empty segments (got {quoted})")));
    }
    Ok(())
}

/// `compare`: its op, both sides, and a literal `matches` pattern, which
/// must compile.
fn compare(e: &Value, at: &Where) -> Result<(), CatalogError> {
    let op = get(e, "op");
    let Some(op) = op
        .and_then(Value::as_str)
        .filter(|o| COMPARE_OPS.contains(o))
    else {
        return Err(at.key("op").error(&format!(
            "must be one of: {} (got {})",
            COMPARE_OPS.join(", "),
            stringify(op)
        )));
    };
    validate_expression(get(e, "lhs"), &at.key("lhs"))?;
    validate_expression(get(e, "rhs"), &at.key("rhs"))?;
    if op == "matches" {
        let rhs = get(e, "rhs");
        let literal = rhs.and_then(|r| get(r, "kind")).and_then(Value::as_str) == Some("literal");
        let pattern = rhs.and_then(|r| get(r, "value")).and_then(Value::as_str);
        if let (true, Some(pattern)) = (literal, pattern) {
            if let Err(err) = js::regexp(pattern) {
                return Err(at
                    .key("rhs")
                    .error(&format!("is not a valid regular expression: {err}")));
            }
        }
    }
    Ok(())
}

/// The cron fields, with the bounds each takes.
const CRON_FIELDS: [(&str, u32, u32); 5] = [
    ("minute", 0, 59),
    ("hour", 0, 23),
    ("day-of-month", 1, 31),
    ("month", 1, 12),
    ("day-of-week", 0, 7),
];

/// flow-spec's `validateCronExpression`: five fields split on runs of
/// JavaScript's whitespace, each `*`, `*/n`, or a comma list of numbers
/// and `a-b` ranges within the field's bounds.
pub(super) fn cron_expression(cron: &str, at: &Where) -> Result<(), CatalogError> {
    let trimmed = js::js_trim(cron);
    // As `"".split(/\s+/)` gives one empty field.
    let fields: Vec<&str> = if trimmed.is_empty() {
        vec![""]
    } else {
        trimmed
            .split(js::is_js_whitespace)
            .filter(|f| !f.is_empty())
            .collect()
    };
    if fields.len() != 5 {
        return Err(at.error(&format!(
            "must have 5 fields (minute hour day-of-month month day-of-week) — got {}",
            fields.len()
        )));
    }
    for (field, (name, lo, hi)) in fields.iter().zip(CRON_FIELDS) {
        if !cron_field(field, lo, hi) {
            return Err(at.error(&format!(
                "{name} field \"{field}\" is not in the supported cron subset \
                 (*, */n, or a comma list of {lo}-{hi} numbers and ranges)"
            )));
        }
    }
    Ok(())
}

fn cron_field(field: &str, lo: u32, hi: u32) -> bool {
    if field == "*" {
        return true;
    }
    if let Some(step) = field.strip_prefix("*/") {
        return digits(step).is_some_and(|n| n >= 1.0);
    }
    field.split(',').all(|part| {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (digits(a), digits(b)),
            None => (digits(part), digits(part)),
        };
        match (a, b) {
            (Some(a), Some(b)) => a >= f64::from(lo) && b <= f64::from(hi) && a <= b,
            _ => false,
        }
    })
}

/// One or more ASCII digits, as `Number` reads them; `None` otherwise.
fn digits(s: &str) -> Option<f64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}
