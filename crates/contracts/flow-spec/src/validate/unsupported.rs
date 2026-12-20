//! flow-spec's reports of what a valid flow uses that its own runtime
//! does not run: `subflow-version-pin`, then `expression-js` in every
//! place the evaluator would meet it, in flow-spec's order.

use serde_json::Value;

use super::{get, object_like, UnsupportedFeature};
use crate::schema::Where;

/// The scan alone, on a flow that already passed the validator.
pub fn unsupported_features(flow: &Value, at: &Where) -> Vec<UnsupportedFeature> {
    let mut found = Vec::new();
    let nodes = get(flow, "nodes")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for (j, node) in nodes.iter().enumerate() {
        let is_subflow = get(node, "kind").and_then(Value::as_str) == Some("subflow");
        if is_subflow
            && get(node, "config")
                .and_then(|c| get(c, "version"))
                .is_some()
        {
            found.push(UnsupportedFeature {
                at: at
                    .key("nodes")
                    .index(j)
                    .key("config")
                    .key("version")
                    .to_string(),
                feature: "subflow-version-pin".to_owned(),
                detail: "subflows resolve by flowId in the loaded catalog; the version pin is \
                         recorded but not enforced"
                    .to_owned(),
            });
        }
    }
    js_expressions(flow, nodes, at, &mut found);
    found
}

/// flow-spec's `reportJsExpressions`.
fn js_expressions(flow: &Value, nodes: &[Value], at: &Where, found: &mut Vec<UnsupportedFeature>) {
    for (j, node) in nodes.iter().enumerate() {
        let here = at.key("nodes").index(j);
        node_config_expressions(node, &here, found);
        if let Some(input) = get(node, "input") {
            if get(input, "kind").is_some_and(Value::is_string) {
                scan(input, &here.key("input"), found);
            } else if let Some(entries) = input.as_object() {
                for (k, sub) in entries {
                    scan(sub, &here.key("input").key(k), found);
                }
            }
        }
        let tags = get(node, "tags");
        if let Some(path) = tags
            .and_then(|t| get(t, "loop"))
            .and_then(|l| get(l, "path"))
        {
            scan(path, &here.key("tags").key("loop").key("path"), found);
        }
        let matcher = tags
            .and_then(|t| get(t, "suspend"))
            .and_then(|s| get(s, "trigger"))
            .and_then(|t| get(t, "matcher"));
        if let Some(matcher) = matcher {
            let place = here
                .key("tags")
                .key("suspend")
                .key("trigger")
                .key("matcher");
            scan(matcher, &place, found);
        }
    }
    let edges = get(flow, "edges")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for (j, edge) in edges.iter().enumerate() {
        if get(edge, "type").and_then(Value::as_str) == Some("conditional") {
            if let Some(condition) = get(edge, "condition") {
                scan(condition, &at.key("edges").index(j).key("condition"), found);
            }
        }
    }
}

/// The expressions a step's config holds, by the step's kind.
fn node_config_expressions(node: &Value, at: &Where, found: &mut Vec<UnsupportedFeature>) {
    let Some(config) = get(node, "config") else {
        return;
    };
    let here = at.key("config");
    match get(node, "kind").and_then(Value::as_str) {
        Some("transform") => {
            if let Some(e) = get(config, "expression") {
                scan(e, &here.key("expression"), found);
            }
        }
        Some("gate") => {
            let assertions = get(config, "assertions").and_then(Value::as_array);
            for (k, a) in assertions.into_iter().flatten().enumerate() {
                if let Some(e) = get(a, "expression") {
                    scan(e, &here.key("assertions").index(k).key("expression"), found);
                }
            }
        }
        Some("tool") => resolvable_record(get(config, "args"), &here.key("args"), found),
        Some("subflow") => resolvable_record(get(config, "input"), &here.key("input"), found),
        Some("trigger") if get(config, "kind").and_then(Value::as_str) == Some("event") => {
            if let Some(matcher) = get(config, "matcher") {
                scan(matcher, &here.key("matcher"), found);
            }
        }
        _ => {}
    }
}

/// Tool args and subflow inputs: only a top-level value shaped as a
/// `literal`, `jsonpath` or `js` expression is resolved; anything else is
/// plain data.
fn resolvable_record(value: Option<&Value>, at: &Where, found: &mut Vec<UnsupportedFeature>) {
    let Some(Value::Object(record)) = value else {
        return;
    };
    for (k, v) in record {
        let kind = get(v, "kind").and_then(Value::as_str);
        if matches!(kind, Some("literal" | "jsonpath" | "js")) {
            scan(v, &at.key(k), found);
        }
    }
}

/// flow-spec's `scanExpressionTree`: through the composition kinds'
/// children only, never into a literal's value.
fn scan(value: &Value, at: &Where, found: &mut Vec<UnsupportedFeature>) {
    if !object_like(Some(value)) {
        return;
    }
    let each = |key: &str, found: &mut Vec<UnsupportedFeature>| {
        let items = get(value, key).and_then(Value::as_array);
        for (i, sub) in items.into_iter().flatten().enumerate() {
            scan(sub, &at.key(key).index(i), found);
        }
    };
    match get(value, "kind").and_then(Value::as_str) {
        Some("js") => found.push(UnsupportedFeature {
            at: at.to_string(),
            feature: "expression-js".to_owned(),
            detail: "the evaluator throws on js expressions; compose compare/all/any/not instead"
                .to_owned(),
        }),
        Some("compare") => {
            for side in ["lhs", "rhs"] {
                if let Some(sub) = get(value, side) {
                    scan(sub, &at.key(side), found);
                }
            }
        }
        Some("all" | "any") => each("exprs", found),
        Some("array") => each("items", found),
        Some("not" | "exists") => {
            if let Some(sub) = get(value, "expr") {
                scan(sub, &at.key("expr"), found);
            }
        }
        Some("object") => {
            let fields = get(value, "fields").and_then(Value::as_object);
            for (k, sub) in fields.into_iter().flatten() {
                scan(sub, &at.key("fields").key(k), found);
            }
        }
        _ => {}
    }
}
