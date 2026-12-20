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

/// Depth-first search: white 0, on the stack 1, done 2. flow-spec's
/// `dfsCycle`, visiting in the same order, with an explicit stack in
/// place of recursion so a long flow takes no stack per step.
fn on_cycle<'a>(
    start: &'a str,
    adjacency: &HashMap<&'a str, Vec<&'a str>>,
    color: &mut HashMap<&'a str, u8>,
) -> bool {
    color.insert(start, 1);
    // Each node being searched, with the index of its next edge.
    let mut stack: Vec<(&'a str, usize)> = vec![(start, 0)];
    while let Some((node, next_edge)) = stack.last_mut() {
        let node = *node;
        let next = adjacency
            .get(node)
            .and_then(|out| out.get(*next_edge))
            .copied();
        *next_edge += 1;
        match next {
            None => {
                color.insert(node, 2);
                stack.pop();
            }
            Some(next) => match color.get(next).copied().unwrap_or(0) {
                1 => return true,
                0 => {
                    color.insert(next, 1);
                    stack.push((next, 0));
                }
                _ => {}
            },
        }
    }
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

    /// Whether every path from `start` reaches `target`: flow-spec's
    /// `mustReach`, with the same memo and the same order of visits (each
    /// outcome in turn, each of its steps until one reaches), on an
    /// explicit stack in place of recursion so a long flow takes no stack
    /// per step.
    fn must_reach(&self, start: &'a str, target: &str, memo: &mut HashMap<&'a str, bool>) -> bool {
        let mut stack: Vec<Visit<'a>> = Vec::new();
        let mut answer = self.enter(start, target, memo, &mut stack);
        while let Some(visit) = stack.last_mut() {
            if let Some(reached) = answer.take() {
                // The answer of the step `visit` was waiting on.
                if reached {
                    visit.outcome += 1;
                    visit.step = 0;
                } else {
                    visit.step += 1;
                }
            }
            let outcomes = self.groups.get(visit.node).map_or(&[][..], Vec::as_slice);
            let next = match outcomes.get(visit.outcome) {
                // Every outcome reaches.
                None => Err(true),
                Some(group) => group.get(visit.step).copied().ok_or(false),
            };
            match next {
                Ok(step) => answer = self.enter(step, target, memo, &mut stack),
                Err(result) => {
                    memo.insert(visit.node, result);
                    stack.pop();
                    answer = Some(result);
                }
            }
        }
        answer.unwrap_or(false)
    }

    /// The start of one `mustReach(node)` call: its answer when it is
    /// known at once, else `None` with the node's visit pushed.
    fn enter(
        &self,
        node: &'a str,
        target: &str,
        memo: &mut HashMap<&'a str, bool>,
        stack: &mut Vec<Visit<'a>>,
    ) -> Option<bool> {
        if node == target {
            return Some(true);
        }
        if let Some(known) = memo.get(node) {
            return Some(*known);
        }
        memo.insert(node, false);
        if !self.groups.contains_key(node) {
            return Some(false);
        }
        stack.push(Visit {
            node,
            outcome: 0,
            step: 0,
        });
        None
    }
}

/// One step being searched by `must_reach`: which outcome and which of
/// its steps it is on.
struct Visit<'a> {
    node: &'a str,
    outcome: usize,
    step: usize,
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A trigger "s0" and `n - 1` steps after it, each joined to the next
    /// by a sequence edge; the last step a join when `join` is given.
    fn chain(n: usize, join: Option<&str>) -> (Vec<Value>, Vec<Value>) {
        let mut nodes: Vec<Value> = (0..n)
            .map(|i| json!({"id": format!("s{i}"), "kind": if i == 0 { "trigger" } else { "transform" }}))
            .collect();
        if let (Some(join), Some(last)) = (join, nodes.last_mut()) {
            last["joinStrategy"] = json!(join);
        }
        let edges = (1..n)
            .map(|i| json!({"from": format!("s{}", i - 1), "to": format!("s{i}"), "type": "sequence"}))
            .collect();
        (nodes, edges)
    }

    /// `f` on a thread with a small stack, so a search that takes stack
    /// for each step would abort the process instead of passing.
    fn on_small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        match std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(f)
            .map(std::thread::JoinHandle::join)
        {
            Ok(Ok(answer)) => answer,
            _ => panic!("the search's thread did not finish"),
        }
    }

    #[test]
    fn the_cycle_search_takes_no_stack_per_step() {
        let at = Where::top("fixture").at("flows[0]");
        let (_, mut edges) = chain(20_000, None);
        let found = on_small_stack({
            let (edges, at) = (edges.clone(), at.clone());
            move || no_cycle(&edges, &at).is_err()
        });
        assert!(!found);
        edges.push(json!({"from": "s19999", "to": "s1", "type": "sequence"}));
        let found = on_small_stack(move || no_cycle(&edges, &at).is_err());
        assert!(found);
    }

    #[test]
    fn the_join_search_takes_no_stack_per_step() {
        let at = Where::top("fixture").at("flows[0]");
        let (nodes, mut edges) = chain(5_000, Some("all"));
        let refused = on_small_stack({
            let (nodes, edges, at) = (nodes.clone(), edges.clone(), at.clone());
            move || join_hazards(&nodes, &edges, &at).is_err()
        });
        assert!(!refused);
        // A condition on the first step that can go straight to the join
        // skips every step between, so the last one is not certain to run.
        edges.push(json!({"from": "s1", "to": "s4999", "type": "conditional"}));
        let refused =
            on_small_stack(move || join_hazards(&nodes, &edges, &at).map_err(|e| e.message));
        assert_eq!(
            refused,
            Err(
                "fixture: flows[0]: node \"s4999\" declares joinStrategy \"all\" requiring 2 of 2 \
                 source(s), but only 1 is guaranteed to run on every execution path — \"s4998\" \
                 can be skipped by conditional routing, leaving the join waiting forever while \
                 the flow silently ends; join over always-run sources or lower the requirement"
                    .to_owned()
            )
        );
    }
}
