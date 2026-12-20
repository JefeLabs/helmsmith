//! The validator's checks of the edges: each edge's shape, the nodes it
//! names, how many of each kind leave one node, where reject edges may
//! start; then the trigger's and the fail endpoints' edges.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;

use super::expression::validate_expression;
use super::nodes::NodeFacts;
use super::{get, non_empty_str, object_like, positive, str_of, stringify};
use crate::error::CatalogError;
use crate::schema::Where;

const EDGE_TYPES: [&str; 5] = ["sequence", "conditional", "fallback", "error", "reject"];

/// How many edges of each type leave each node.
pub(super) type Outgoing<'a> = HashMap<&'a str, BTreeMap<&'a str, usize>>;

/// What the edge pass counts as it goes.
#[derive(Default)]
pub(super) struct Counts<'a> {
    pub outgoing: Outgoing<'a>,
    pub incoming: HashMap<&'a str, usize>,
    catch_alls: HashMap<&'a str, usize>,
    error_names: HashMap<&'a str, HashSet<&'a str>>,
}

/// Every edge in order: its shape, then the rules that need the nodes.
pub(super) fn edge_pass<'a>(
    edges: &'a [Value],
    at: &Where,
    facts: &NodeFacts<'a>,
) -> Result<Counts<'a>, CatalogError> {
    let mut counts = Counts::default();
    for (j, edge) in edges.iter().enumerate() {
        let here = at.key("edges").index(j);
        validate_edge(edge, &here)?;
        let from = str_of(get(edge, "from"));
        let to = str_of(get(edge, "to"));
        let kind = str_of(get(edge, "type"));
        for (end, id) in [("from", from), ("to", to)] {
            if !facts.ids.contains(id) {
                return Err(here
                    .key(end)
                    .error(&format!("references unknown node \"{id}\"")));
            }
        }
        *counts
            .outgoing
            .entry(from)
            .or_default()
            .entry(kind)
            .or_default() += 1;
        *counts.incoming.entry(to).or_default() += 1;
        if matches!(kind, "error" | "fallback" | "reject") && facts.joins.contains(to) {
            return Err(here.key("to").error_colon(&format!(
                "node \"{to}\" declares joinStrategy — joins count forward (sequence/conditional) \
                 incoming edges only; an '{kind}' edge may not target it"
            )));
        }
        if kind == "error" {
            error_edge(edge, from, &here, &mut counts)?;
        }
        cardinality(kind, from, &here, &counts)?;
        if kind == "reject" {
            reject_edge(edge, from, &here, facts)?;
        }
    }
    Ok(counts)
}

/// An error edge: at most one catch-all per source, and no error name an
/// earlier `on` entry from the same source already claims.
fn error_edge<'a>(
    edge: &'a Value,
    from: &'a str,
    at: &Where,
    counts: &mut Counts<'a>,
) -> Result<(), CatalogError> {
    let names = match get(edge, "on") {
        Some(Value::Array(on)) if !on.is_empty() => on,
        _ => {
            let n = counts.catch_alls.entry(from).or_default();
            *n += 1;
            if *n > 1 {
                return Err(at.error_colon(
                    "at most one catch-all 'error' edge (no \"on\" list) allowed per source node",
                ));
            }
            return Ok(());
        }
    };
    let seen = counts.error_names.entry(from).or_default();
    for (k, name) in names.iter().enumerate() {
        let name = str_of(Some(name));
        if !seen.insert(name) {
            return Err(at.key("on").index(k).error_colon(&format!(
                "\"{name}\" already appears in an earlier 'on' entry for source \"{from}\" — \
                 the router picks the first declared match, so this entry can never fire"
            )));
        }
    }
    Ok(())
}

/// At most one fallback and one reject edge per source.
fn cardinality(kind: &str, from: &str, at: &Where, counts: &Counts) -> Result<(), CatalogError> {
    if !matches!(kind, "fallback" | "reject") {
        return Ok(());
    }
    let n = counts
        .outgoing
        .get(from)
        .and_then(|m| m.get(kind))
        .copied()
        .unwrap_or(0);
    if n > 1 {
        return Err(at.error_colon(&format!(
            "at most one '{kind}' edge allowed per source node"
        )));
    }
    Ok(())
}

/// A reject edge starts at a gate or an approval-tagged step, and its
/// escalation names a known node.
fn reject_edge(
    edge: &Value,
    from: &str,
    at: &Where,
    facts: &NodeFacts,
) -> Result<(), CatalogError> {
    let from_kind = facts.kinds.get(from).copied().unwrap_or("undefined");
    if from_kind != "gate" && !facts.approvals.contains(from) {
        return Err(at.error_colon(&format!(
            "reject edges may only originate from kind:'gate' nodes or Approval-tagged nodes \
             (source \"{from}\" is kind:'{from_kind}' without approval tag)"
        )));
    }
    if let Some(oma) = get(edge, "onMaxAttempts") {
        let escalate = get(oma, "kind").and_then(Value::as_str) == Some("escalate");
        if let (true, Some(to)) = (escalate, get(oma, "to").and_then(Value::as_str)) {
            if !facts.ids.contains(to) {
                return Err(at
                    .key("onMaxAttempts")
                    .key("to")
                    .error(&format!("references unknown node \"{to}\"")));
            }
        }
    }
    Ok(())
}

/// flow-spec's `validateEdge`: one edge's own shape.
fn validate_edge(value: &Value, at: &Where) -> Result<(), CatalogError> {
    if !object_like(Some(value)) {
        return Err(at.error("must be an object"));
    }
    for end in ["from", "to"] {
        if non_empty_str(get(value, end)).is_none() {
            return Err(at.key(end).error("must be a non-empty string"));
        }
    }
    let kind = get(value, "type");
    let Some(kind) = kind
        .and_then(Value::as_str)
        .filter(|k| EDGE_TYPES.contains(k))
    else {
        return Err(at.key("type").error(&format!(
            "must be one of: {} (got {})",
            EDGE_TYPES.join(", "),
            stringify(kind)
        )));
    };
    match kind {
        "conditional" => validate_expression(get(value, "condition"), &at.key("condition")),
        "error" => error_names(get(value, "on"), &at.key("on")),
        "reject" => reject_shape(value, at),
        _ => Ok(()),
    }
}

fn error_names(on: Option<&Value>, at: &Where) -> Result<(), CatalogError> {
    let Some(on) = on else {
        return Ok(());
    };
    let Value::Array(names) = on else {
        return Err(at.error("must be an array of error names when present"));
    };
    for (k, name) in names.iter().enumerate() {
        if non_empty_str(Some(name)).is_none() {
            return Err(at.index(k).error("must be a non-empty string"));
        }
    }
    Ok(())
}

fn reject_shape(edge: &Value, at: &Where) -> Result<(), CatalogError> {
    if get(edge, "maxAttempts").is_some_and(|m| !positive(m)) {
        return Err(at
            .key("maxAttempts")
            .error("must be a positive number when present"));
    }
    let Some(oma) = get(edge, "onMaxAttempts") else {
        return Ok(());
    };
    let here = at.key("onMaxAttempts");
    if !object_like(Some(oma)) {
        return Err(here.error("must be an object when present"));
    }
    let kind = get(oma, "kind");
    match kind.and_then(Value::as_str) {
        Some("fail") => Ok(()),
        Some("escalate") => match non_empty_str(get(oma, "to")) {
            Some(_) => Ok(()),
            None => Err(here.key("to").error("must be a non-empty string")),
        },
        _ => Err(here.key("kind").error(&format!(
            "must be 'fail' or 'escalate' (got {})",
            stringify(kind)
        ))),
    }
}

/// A trigger has no incoming edge and at least one outgoing; a step
/// marked `terminal: 'fail'` has none outgoing.
pub(super) fn trigger_and_terminal_rules(
    nodes: &[Value],
    at: &Where,
    counts: &Counts,
) -> Result<(), CatalogError> {
    let total = |id: &str| {
        counts
            .outgoing
            .get(id)
            .map_or(0, |m| m.values().sum::<usize>())
    };
    for node in nodes {
        if get(node, "kind").and_then(Value::as_str) != Some("trigger") {
            continue;
        }
        let id = str_of(get(node, "id"));
        if counts.incoming.get(id).copied().unwrap_or(0) > 0 {
            return Err(at.error_colon(&format!(
                "trigger node \"{id}\" must have no incoming edges"
            )));
        }
        if total(id) == 0 {
            return Err(at.error_colon(&format!(
                "trigger node \"{id}\" must have at least one outgoing edge"
            )));
        }
    }
    for node in nodes {
        if get(node, "terminal").and_then(Value::as_str) != Some("fail") {
            continue;
        }
        let id = str_of(get(node, "id"));
        let out = total(id);
        if out > 0 {
            return Err(at.error_colon(&format!(
                "node \"{id}\" declares terminal:'fail' but has {out} outgoing edge(s) — \
                 failure endpoints must be terminal (no outgoing edges)"
            )));
        }
    }
    Ok(())
}
