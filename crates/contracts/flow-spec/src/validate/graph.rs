//! The validator's graph rules: only reject edges may form a cycle, and
//! two kinds of join that can wait forever are refused.
//!
//! A join counts arrivals over its sequence and conditional edges. It is
//! refused when fewer of its sources are certain to run than it needs:
//! "certain" means every success outcome of every step on the way leads
//! there (each conditional edge is an outcome; the sequence edges, or
//! else the fallback edges, are the other; a step with neither ends the
//! branch). It is also refused inside a reject cycle, since it fires at
//! most once per run.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{get, str_of};
use crate::error::CatalogError;
use crate::js;
use crate::schema::Where;

/// An edge's ends and type, already checked.
struct EdgeView<'a> {
    from: &'a str,
    to: &'a str,
    kind: &'a str,
}

fn edge_views(edges: &[Value]) -> Vec<EdgeView<'_>> {
    edges
        .iter()
        .map(|e| EdgeView {
            from: str_of(get(e, "from")),
            to: str_of(get(e, "to")),
            kind: str_of(get(e, "type")),
        })
        .collect()
}

/// flow-spec's cycle check on every edge but the reject ones.
pub(super) fn no_cycle(edges: &[Value], at: &Where) -> Result<(), CatalogError> {
    let mut adjacency: HashMap<&str, Vec<&str>> = HashMap::new();
    for e in edge_views(edges).into_iter().filter(|e| e.kind != "reject") {
        adjacency.entry(e.from).or_default().push(e.to);
    }
    let mut color: HashMap<&str, u8> = HashMap::new();
    for node in adjacency.keys() {
        if color.get(node).copied().unwrap_or(0) == 0 && on_cycle(node, &adjacency, &mut color) {
            return Err(at.error_colon(
                "cycle detected on non-reject edges (only reject edges may form cycles for \
                 retry-with-context loops)",
            ));
        }
    }
    Ok(())
}

/// Depth-first search: white 0, on the stack 1, done 2.
fn on_cycle<'a>(
    node: &'a str,
    adjacency: &HashMap<&'a str, Vec<&'a str>>,
    color: &mut HashMap<&'a str, u8>,
) -> bool {
    color.insert(node, 1);
    for next in adjacency.get(node).into_iter().flatten() {
        match color.get(next).copied().unwrap_or(0) {
            1 => return true,
            0 if on_cycle(next, adjacency, color) => return true,
            _ => {}
        }
    }
    color.insert(node, 2);
    false
}

/// flow-spec's `validateJoinHazards`.
pub(super) fn join_hazards(
    nodes: &[Value],
    edges: &[Value],
    at: &Where,
) -> Result<(), CatalogError> {
    let Some(trigger) = nodes
        .iter()
        .find(|n| get(n, "kind").and_then(Value::as_str) == Some("trigger"))
    else {
        return Ok(());
    };
    let trigger = str_of(get(trigger, "id"));
    let edges = edge_views(edges);
    let joins: Vec<(&str, &Value)> = nodes
        .iter()
        .filter_map(|n| get(n, "joinStrategy").map(|s| (str_of(get(n, "id")), s)))
        .collect();
    let routes = Routes::new(nodes, &edges);
    for (join, strategy) in &joins {
        under_guaranteed(join, strategy, trigger, &edges, &routes, at)?;
    }
    in_reject_cycle(&joins, &edges, at)
}

/// Each step's success outcomes, as groups of the steps they lead to.
struct Routes<'a> {
    groups: HashMap<&'a str, Vec<Vec<&'a str>>>,
}

impl<'a> Routes<'a> {
    fn new(nodes: &'a [Value], edges: &[EdgeView<'a>]) -> Self {
        let mut groups = HashMap::new();
        for node in nodes {
            let id = str_of(get(node, "id"));
            let leaving = |kind: &str| -> Vec<&'a str> {
                edges
                    .iter()
                    .filter(|e| e.from == id && e.kind == kind)
                    .map(|e| e.to)
                    .collect()
            };
            let mut outcomes: Vec<Vec<&str>> = leaving("conditional")
                .into_iter()
                .map(|c| vec![c])
                .collect();
            let sequence = leaving("sequence");
            let fallback = leaving("fallback");
            outcomes.push(if sequence.is_empty() {
                fallback
            } else {
                sequence
            });
            groups.insert(id, outcomes);
        }
        Routes { groups }
    }

    /// Whether every path from `start` reaches `target`.
    fn must_reach(&self, start: &'a str, target: &str, memo: &mut HashMap<&'a str, bool>) -> bool {
        if start == target {
            return true;
        }
        if let Some(known) = memo.get(start) {
            return *known;
        }
        memo.insert(start, false);
        let result = match self.groups.get(start) {
            Some(groups) => groups
                .iter()
                .all(|group| group.iter().any(|next| self.must_reach(next, target, memo))),
            None => false,
        };
        memo.insert(start, result);
        result
    }
}

fn under_guaranteed(
    join: &str,
    strategy: &Value,
    trigger: &str,
    edges: &[EdgeView],
    routes: &Routes,
    at: &Where,
) -> Result<(), CatalogError> {
    let mut sources: Vec<&str> = Vec::new();
    for e in edges {
        if matches!(e.kind, "sequence" | "conditional")
            && e.to == join
            && !sources.contains(&e.from)
        {
            sources.push(e.from);
        }
    }
    let count = sources.len() as f64;
    let required = match strategy.as_str() {
        Some("all") => count,
        Some("any") => 1.0,
        _ => get(strategy, "nOfM")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            .min(count),
    };
    let guaranteed: Vec<&str> = sources
        .iter()
        .copied()
        .filter(|s| routes.must_reach(trigger, s, &mut HashMap::new()))
        .collect();
    if (guaranteed.len() as f64) >= required {
        return Ok(());
    }
    let skippable: Vec<String> = sources
        .iter()
        .filter(|s| !guaranteed.contains(s))
        .map(|s| format!("\"{s}\""))
        .collect();
    Err(at.error_colon(&format!(
        "node \"{join}\" declares joinStrategy {} requiring {} of {} source(s), but only {} {} \
         guaranteed to run on every execution path — {} can be skipped by conditional routing, \
         leaving the join waiting forever while the flow silently ends; join over always-run \
         sources or lower the requirement",
        js::js_stringify(Some(strategy)),
        js::number_to_string(required),
        sources.len(),
        guaranteed.len(),
        if guaranteed.len() == 1 { "is" } else { "are" },
        skippable.join(", ")
    )))
}

/// A join is inside a reject cycle when it is forward-reachable from a
/// reject edge's target and can forward-reach that edge's source.
fn in_reject_cycle(
    joins: &[(&str, &Value)],
    edges: &[EdgeView],
    at: &Where,
) -> Result<(), CatalogError> {
    let mut forward: HashMap<&str, Vec<&str>> = HashMap::new();
    for e in edges {
        if matches!(e.kind, "sequence" | "conditional" | "fallback") {
            forward.entry(e.from).or_default().push(e.to);
        }
    }
    let reach = |from: &str| -> HashSet<&str> {
        let mut seen = HashSet::new();
        let mut stack = vec![from];
        while let Some(cur) = stack.pop() {
            for next in forward.get(cur).into_iter().flatten() {
                if seen.insert(*next) {
                    stack.push(next);
                }
            }
        }
        seen
    };
    for e in edges.iter().filter(|e| e.kind == "reject") {
        let mut on_cycle = reach(e.to);
        on_cycle.insert(e.to);
        for (join, _) in joins {
            if on_cycle.contains(join) && (*join == e.from || reach(join).contains(e.from)) {
                return Err(at.error_colon(&format!(
                    "node \"{join}\" declares joinStrategy inside a reject cycle (reject edge \
                     \"{}\" → \"{}\") — the barrier fires at most once per run, so retry passes \
                     skip the join; move it out of the retry cycle",
                    e.from, e.to
                )));
            }
        }
    }
    Ok(())
}
