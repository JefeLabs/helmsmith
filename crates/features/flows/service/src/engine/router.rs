//! flow-spec's router, as harness-core's `buildRouter` runs it: where a
//! step's exit goes. Its precedence: a reject with a reject edge goes back
//! while its attempts last (then escalates, or fails the run); an error
//! goes to the first error edge naming it, else the catch-all, else (with
//! `onError: fallback`) the fallback edge, else fails the run; anything
//! else (a success, or a reject with no reject edge) takes the first
//! conditional edge whose condition holds, else every sequence edge, else
//! the fallback edge, else ends its branch.

use helmsmith_flow_spec::expression::JsNotRun;
use helmsmith_flow_spec::run::{ExitKind, NodeExit};
use helmsmith_flow_spec::{Edge, Expression, OnError, OnMaxAttempts};

/// The reject edge's `maxAttempts` when the flow gives none.
pub(crate) const DEFAULT_REJECT_LIMIT: f64 = 3.0;

/// Where an exit goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Route {
    /// An arrival at each of these steps, in edge order.
    To(Vec<String>),
    /// Back along the reject edge, with the rejection.
    SentBack(String),
    /// On to the escalation's step, the reject's limit reached.
    Escalate(String),
    /// The branch ends here.
    End,
    /// A reject past its limit, with no escalation: the run fails.
    RejectLimit,
    /// An error no edge takes: the run fails.
    Unhandled,
}

/// Where the exit of step `from` goes, over its flow's `edges`.
/// `attempts` is `$.attempts.<from>` after the exit; `holds` evaluates a
/// conditional edge's condition against the run's state.
///
/// # Errors
///
/// [`JsNotRun`] when a condition reached is a `js` expression.
pub(crate) fn route(
    from: &str,
    edges: &[Edge],
    exit: &NodeExit,
    attempts: f64,
    on_error: Option<OnError>,
    holds: &mut dyn FnMut(&Expression) -> Result<bool, JsNotRun>,
) -> Result<Route, JsNotRun> {
    let out: Vec<&Edge> = edges.iter().filter(|e| from_of(e) == from).collect();
    let fallback = out.iter().find_map(|e| match e {
        Edge::Fallback { to, .. } => Some(to.clone()),
        _ => None,
    });
    if exit.kind == ExitKind::Reject {
        let reject = out.iter().find_map(|e| match e {
            Edge::Reject {
                to,
                max_attempts,
                on_max_attempts,
                ..
            } => Some((to, max_attempts, on_max_attempts)),
            _ => None,
        });
        if let Some((to, max, on_max)) = reject {
            if attempts < max.unwrap_or(DEFAULT_REJECT_LIMIT) {
                return Ok(Route::SentBack(to.clone()));
            }
            return Ok(match on_max {
                Some(OnMaxAttempts::Escalate { to }) => Route::Escalate(to.clone()),
                Some(OnMaxAttempts::Fail {}) | None => Route::RejectLimit,
            });
        }
    }
    if exit.kind == ExitKind::Error {
        let name = exit.error_name.as_deref();
        let named = name.and_then(|name| {
            out.iter().find_map(|e| match e {
                Edge::Error {
                    to, on: Some(on), ..
                } if !on.is_empty() && on.iter().any(|n| n == name) => Some(to.clone()),
                _ => None,
            })
        });
        let catch_all = || {
            out.iter().find_map(|e| match e {
                Edge::Error { to, on, .. } if on.as_ref().is_none_or(Vec::is_empty) => {
                    Some(to.clone())
                }
                _ => None,
            })
        };
        if let Some(to) = named.or_else(catch_all) {
            return Ok(Route::To(vec![to]));
        }
        if on_error == Some(OnError::Fallback) {
            if let Some(to) = fallback {
                return Ok(Route::To(vec![to]));
            }
        }
        return Ok(Route::Unhandled);
    }
    for edge in &out {
        if let Edge::Conditional { to, condition, .. } = edge {
            if holds(condition)? {
                return Ok(Route::To(vec![to.clone()]));
            }
        }
    }
    let sequence: Vec<String> = out
        .iter()
        .filter_map(|e| match e {
            Edge::Sequence { to, .. } => Some(to.clone()),
            _ => None,
        })
        .collect();
    if !sequence.is_empty() {
        return Ok(Route::To(sequence));
    }
    Ok(fallback.map_or(Route::End, |to| Route::To(vec![to])))
}

/// An edge's source.
pub(crate) fn from_of(edge: &Edge) -> &str {
    match edge {
        Edge::Sequence { from, .. }
        | Edge::Conditional { from, .. }
        | Edge::Fallback { from, .. }
        | Edge::Error { from, .. }
        | Edge::Reject { from, .. } => from,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn edges(value: serde_json::Value) -> Vec<Edge> {
        serde_json::from_value(value).unwrap()
    }

    fn exit(kind: ExitKind, name: Option<&str>) -> NodeExit {
        NodeExit {
            node_id: "a".into(),
            kind,
            error_name: name.map(str::to_owned),
            error_message: None,
        }
    }

    /// A condition is true when it is the literal `true`.
    fn literal(expr: &Expression) -> Result<bool, JsNotRun> {
        match expr {
            Expression::Literal { value } => Ok(value == &json!(true)),
            Expression::Js { .. } => Err(JsNotRun),
            _ => Ok(false),
        }
    }

    fn to(steps: &[&str]) -> Route {
        Route::To(steps.iter().map(|s| (*s).to_owned()).collect())
    }

    #[test]
    fn every_row_of_the_precedence_routes_as_flow_spec_does() {
        let t = json!({"kind": "literal", "value": true});
        let f = json!({"kind": "literal", "value": false});
        let all = edges(json!([
            {"type": "reject", "from": "a", "to": "back", "maxAttempts": 2},
            {"type": "error", "from": "a", "to": "on-timeout", "on": ["Timeout"]},
            {"type": "error", "from": "a", "to": "catch-all"},
            {"type": "conditional", "from": "a", "to": "if-false", "condition": f},
            {"type": "conditional", "from": "a", "to": "if-true", "condition": t},
            {"type": "sequence", "from": "a", "to": "s1"},
            {"type": "sequence", "from": "a", "to": "s2"},
            {"type": "fallback", "from": "a", "to": "fb"},
            {"type": "sequence", "from": "other", "to": "elsewhere"}
        ]));
        let seq_only = edges(json!([
            {"type": "sequence", "from": "a", "to": "s1"},
            {"type": "sequence", "from": "a", "to": "s2"},
            {"type": "fallback", "from": "a", "to": "fb"}
        ]));
        let fallback_only = edges(json!([{"type": "fallback", "from": "a", "to": "fb"}]));
        let escalating = edges(json!([
            {"type": "reject", "from": "a", "to": "back", "onMaxAttempts": {"kind": "escalate", "to": "fix"}}
        ]));
        let failing = edges(json!([
            {"type": "reject", "from": "a", "to": "back", "maxAttempts": 1, "onMaxAttempts": {"kind": "fail"}}
        ]));
        let success = exit(ExitKind::Success, None);
        let reject = exit(ExitKind::Reject, None);
        let timeout = exit(ExitKind::Error, Some("Timeout"));
        let boom = exit(ExitKind::Error, Some("Boom"));
        type Row<'a> = (&'a [Edge], &'a NodeExit, f64, Option<OnError>, Route);
        let table: Vec<Row> = vec![
            (&all, &reject, 1.0, None, Route::SentBack("back".into())),
            (&all, &reject, 2.0, None, Route::RejectLimit),
            (
                &escalating,
                &reject,
                2.0,
                None,
                Route::SentBack("back".into()),
            ),
            (
                &escalating,
                &reject,
                3.0,
                None,
                Route::Escalate("fix".into()),
            ),
            (&failing, &reject, 1.0, None, Route::RejectLimit),
            (&all, &timeout, 0.0, None, to(&["on-timeout"])),
            (&all, &boom, 0.0, None, to(&["catch-all"])),
            (&seq_only, &boom, 0.0, None, Route::Unhandled),
            (&seq_only, &boom, 0.0, Some(OnError::Fallback), to(&["fb"])),
            (&all, &success, 0.0, None, to(&["if-true"])),
            (&seq_only, &success, 0.0, None, to(&["s1", "s2"])),
            (&seq_only, &reject, 1.0, None, to(&["s1", "s2"])),
            (&fallback_only, &success, 0.0, None, to(&["fb"])),
            (&[], &success, 0.0, None, Route::End),
            (&[], &reject, 1.0, None, Route::End),
        ];
        for (i, (edges, exit, attempts, on_error, want)) in table.into_iter().enumerate() {
            let got = route("a", edges, exit, attempts, on_error, &mut literal).unwrap();
            assert_eq!(got, want, "row {i}");
        }
    }

    #[test]
    fn a_js_condition_is_an_error() {
        let js = edges(json!([
            {"type": "conditional", "from": "a", "to": "b", "condition": {"kind": "js", "expression": "true"}}
        ]));
        let got = route(
            "a",
            &js,
            &exit(ExitKind::Success, None),
            0.0,
            None,
            &mut literal,
        );
        assert_eq!(got, Err(JsNotRun));
    }
}
