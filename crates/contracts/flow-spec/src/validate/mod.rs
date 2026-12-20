//! flow-spec's validator (`validateFlowCatalog`), ported check for check:
//! each check runs in flow-spec's order, so the first error is
//! flow-spec's, and each sentence is flow-spec's, with its place.
//!
//! Three refusals at load are Helmsmith's own, where flow-spec takes the
//! flow:
//! - **A flow of more than [`MAX_STEPS`] steps or [`MAX_CONNECTIONS`]
//!   edges,** refused after the checks of its `nodes` and `edges` arrays
//!   and before any check of a step, with a sentence of Helmsmith's.
//! - **A `\u{…}` escape in a literal pattern,** refused with flow-spec's
//!   invalid-pattern sentence and a detail of Helmsmith's (see
//!   [`crate::js`]).
//! - **An output schema naming a name every JavaScript object inherits,**
//!   in `properties` or `required`, refused with a sentence of
//!   Helmsmith's (see [`crate::schema`]).
//!
//! It reads the file as raw JSON, as flow-spec reads `unknown`: a value
//! of the wrong type is a refusal with a sentence, never a parse error.
//! As in JavaScript, reading a named field of an array or of a plain
//! value gives undefined.

mod edges;
mod expression;
mod graph;
mod nodes;
mod unsupported;

pub use unsupported::unsupported_features;

use std::collections::HashSet;

use serde_json::Value;

use crate::error::CatalogError;
use crate::place::Where;

/// The most steps a flow may have, its trigger counted. flow-spec has no
/// bound; this one keeps every pass over a flow small.
pub const MAX_STEPS: usize = 1000;

/// The most edges a flow may have. flow-spec has no bound; this one
/// keeps every pass over a flow's edges small.
pub const MAX_CONNECTIONS: usize = 10_000;

/// The caller's choices for validation. Made with [`Default`] or
/// [`ValidateOptions::with_cli_adapters`], so a choice added later is not
/// a break.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct ValidateOptions {
    /// The adapters taken as command-line ones, replacing the rule that an
    /// adapter id ending in `-cli` is one.
    pub cli_adapters: Option<Vec<String>>,
}

impl ValidateOptions {
    /// The defaults, with `adapters` taken as the command-line ones.
    pub fn with_cli_adapters(adapters: Vec<String>) -> ValidateOptions {
        ValidateOptions {
            cli_adapters: Some(adapters),
        }
    }
}

/// A feature a valid flow uses that flow-spec's own runtime does not run,
/// as flow-spec reports it: `at` is the place, written as flow-spec's
/// `where` (`fixture: flows[0].nodes[1].config.version`), and `path` the
/// place alone (`flows[0].nodes[1].config.version`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedFeature {
    pub at: String,
    pub path: String,
    pub feature: String,
    pub detail: String,
}

/// flow-spec's `validateFlowCatalog`: the catalog `value`, its messages
/// starting with `label`.
///
/// # Errors
///
/// The first check the catalog fails, with flow-spec's sentence.
pub fn validate_catalog(
    value: &Value,
    label: &str,
    opts: &ValidateOptions,
) -> Result<Vec<UnsupportedFeature>, CatalogError> {
    let top = Where::top(label);
    if !object_like(Some(value)) {
        return Err(top.error_colon("top-level must be an object"));
    }
    let Some(Value::Array(flows)) = get(value, "flows") else {
        return Err(top.error_colon("missing \"flows\" array"));
    };
    let mut ids = HashSet::new();
    let mut reports = Vec::new();
    for (i, flow) in flows.iter().enumerate() {
        reports.extend(flow_at(flow, &top.at(&format!("flows[{i}]")), opts)?);
        let id = str_of(get(flow, "id"));
        if !ids.insert(id) {
            return Err(top.error_colon(&format!("duplicate flow id \"{id}\"")));
        }
    }
    Ok(reports)
}

/// One flow, validated as the catalog `{ "flows": [flow] }` would
/// validate it, without copying it.
///
/// # Errors
///
/// The first check the flow fails, with flow-spec's sentence.
pub fn validate_flow(
    flow: &Value,
    label: &str,
    opts: &ValidateOptions,
) -> Result<Vec<UnsupportedFeature>, CatalogError> {
    flow_at(flow, &Where::top(label).at("flows[0]"), opts)
}

/// flow-spec's `validateFlow`, in its passes.
fn flow_at(
    value: &Value,
    at: &Where,
    opts: &ValidateOptions,
) -> Result<Vec<UnsupportedFeature>, CatalogError> {
    if !object_like(Some(value)) {
        return Err(at.error("must be an object"));
    }
    flow_header(value, at)?;
    let (nodes, edges) = match (get(value, "nodes"), get(value, "edges")) {
        (Some(Value::Array(nodes)), _) if nodes.is_empty() => {
            return Err(at.key("nodes").error("must be a non-empty array"))
        }
        (Some(Value::Array(nodes)), Some(Value::Array(edges))) => (nodes, edges),
        (Some(Value::Array(_)), _) => {
            return Err(at.key("edges").error("must be an array (may be empty)"))
        }
        _ => return Err(at.key("nodes").error("must be a non-empty array")),
    };
    if nodes.len() > MAX_STEPS {
        return Err(at.key("nodes").error_colon(&format!(
            "This flow has {} steps; Helmsmith runs flows of at most {} steps.",
            grouped(nodes.len()),
            grouped(MAX_STEPS)
        )));
    }
    if edges.len() > MAX_CONNECTIONS {
        return Err(at.key("edges").error_colon(&format!(
            "This flow has {} connections; Helmsmith runs flows of at most {} connections.",
            grouped(edges.len()),
            grouped(MAX_CONNECTIONS)
        )));
    }
    let facts = nodes::node_pass(nodes, at, opts)?;
    let counts = edges::edge_pass(edges, at, &facts)?;
    edges::trigger_and_terminal_rules(nodes, at, &counts)?;
    graph::no_cycle(edges, at)?;
    if !facts.joins.is_empty() {
        graph::join_hazards(nodes, edges, at)?;
    }
    // flow-spec gathers its reports only when a caller asks for them;
    // here they are always gathered, which is the same thing.
    Ok(unsupported_features(value, at))
}

/// The flow's own fields, up to its nodes: id, version, kind and the
/// output contract.
fn flow_header(flow: &Value, at: &Where) -> Result<(), CatalogError> {
    if non_empty_str(get(flow, "id")).is_none() {
        return Err(at.key("id").error("must be a non-empty string"));
    }
    if let Some(version) = get(flow, "version") {
        if non_empty_str(Some(version)).is_none() {
            return Err(at
                .key("version")
                .error("must be a non-empty string when present"));
        }
    }
    const FLOW_KINDS: [&str; 3] = ["work", "job-definition", "post-job"];
    let kind = get(flow, "kind");
    if let Some(k) = kind {
        if !k.as_str().is_some_and(|k| FLOW_KINDS.contains(&k)) {
            return Err(at.key("kind").error(&format!(
                "must be one of: {} (got {})",
                FLOW_KINDS.join(", "),
                stringify(kind)
            )));
        }
    }
    let output = get(flow, "output");
    if let Some(output) = output {
        nodes::flow_output_contract(output, &at.key("output"))?;
    }
    if kind.and_then(Value::as_str) == Some("job-definition")
        && output.and_then(|o| get(o, "kind")).and_then(Value::as_str) != Some("job-intent")
    {
        return Err(at.error_colon("kind 'job-definition' requires output.kind 'job-intent'"));
    }
    Ok(())
}

/// A count with its thousands grouped by commas: `20,000`.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// A field of an object; undefined (`None`) for anything else, as
/// JavaScript reads a named field of an array or a plain value.
pub(crate) fn get<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.as_object()?.get(key)
}

/// JavaScript's `!!x && typeof x === 'object'`: an object or an array.
pub(crate) fn object_like(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Object(_) | Value::Array(_)))
}

/// A string that is not empty, as `typeof x === 'string' && x` reads it.
pub(crate) fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// A field already checked to be a string; empty otherwise.
pub(crate) fn str_of(value: Option<&Value>) -> &str {
    value.and_then(Value::as_str).unwrap_or("")
}

/// A number above zero, as `typeof x === 'number' && x > 0` reads it.
pub(crate) fn positive(value: &Value) -> bool {
    value.as_f64().is_some_and(|n| n > 0.0)
}

/// `JSON.stringify(x)` of a field, `undefined` when it is absent.
pub(crate) fn stringify(value: Option<&Value>) -> String {
    crate::js::js_stringify(value)
}
