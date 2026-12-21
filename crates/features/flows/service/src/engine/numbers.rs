//! The flow's numbers this build uses, each checked against its range
//! before a run starts (or a stored run is read), so none is ever clamped
//! or reaches a conversion that can panic. flow-spec's schema bounds none
//! of them. An agent's `config.model` and `config.effort` are checked
//! here too: a model name, and one of the efforts' names.

use helmsmith_flow_spec::{BackoffPolicy, Edge, FlowDef, JoinStrategy, StepConfig, TaskStep};
use helmsmith_protocol::agent::{is_model_name, Effort};
use helmsmith_protocol::flow::FlowNotRun;
use serde_json::{Map, Value};

/// The id of every number line.
pub const NUMBER_ID: &str = "number-out-of-range";
/// The id of a line of an agent's `config.model` or `config.effort`.
pub const CONFIG_ID: &str = "agent-config";
/// Thirty days in milliseconds: the longest time limit or wait.
pub(crate) const MAX_MS: f64 = 2_592_000_000.0;
/// The most tries, reject rounds or join sources a number may name.
pub(crate) const MAX_COUNT: f64 = 1_000.0;
/// The largest backoff multiplier.
pub(crate) const MAX_MULTIPLIER: f64 = 100.0;

/// One number's range: its bounds, whether it must be whole, and its words.
struct Range {
    low: f64,
    high: f64,
    whole: bool,
    words: &'static str,
}

const TIMEOUT: Range = Range {
    low: 1.0,
    high: MAX_MS,
    whole: true,
    words: "a whole number from 1 to 2,592,000,000",
};
const COUNT: Range = Range {
    low: 1.0,
    high: MAX_COUNT,
    whole: true,
    words: "a whole number from 1 to 1,000",
};
const WAIT: Range = Range {
    low: 0.0,
    high: MAX_MS,
    whole: true,
    words: "a whole number from 0 to 2,592,000,000",
};
const MULTIPLIER: Range = Range {
    low: 1.0,
    high: MAX_MULTIPLIER,
    whole: false,
    words: "a finite number from 1 to 100",
};

/// The number lines: every number of the flow outside the range this build
/// uses, in the flow's order (each step's own, then its reject edge's).
pub fn check_numbers(flow: &FlowDef) -> Vec<FlowNotRun> {
    let mut lines = Vec::new();
    for step in &flow.nodes {
        step_numbers(step, &mut lines);
        for edge in &flow.edges {
            if let Edge::Reject {
                from,
                max_attempts: Some(max),
                ..
            } = edge
            {
                if *from == step.id {
                    check(
                        &step.id,
                        "reject edge's maxAttempts",
                        *max,
                        &COUNT,
                        &mut lines,
                    );
                }
            }
        }
    }
    lines
}

fn step_numbers(step: &TaskStep, lines: &mut Vec<FlowNotRun>) {
    let id = &step.id;
    if let Some(policy) = &step.policy {
        if let Some(timeout) = policy.timeout {
            check(id, "timeout", timeout, &TIMEOUT, lines);
        }
        if let Some(retry) = &policy.retry {
            check(id, "retry.maxAttempts", retry.max_attempts, &COUNT, lines);
            match &retry.backoff {
                Some(BackoffPolicy::Fixed { ms }) => check(id, "backoff.ms", *ms, &WAIT, lines),
                Some(BackoffPolicy::Exponential {
                    base_ms,
                    multiplier,
                    max_ms,
                }) => {
                    check(id, "backoff.baseMs", *base_ms, &WAIT, lines);
                    if let Some(multiplier) = multiplier {
                        check(id, "backoff.multiplier", *multiplier, &MULTIPLIER, lines);
                    }
                    if let Some(max_ms) = max_ms {
                        check(id, "backoff.maxMs", *max_ms, &WAIT, lines);
                    }
                }
                None => {}
            }
        }
    }
    if let Some(JoinStrategy::NOfM { n_of_m }) = step.join_strategy {
        check(id, "joinStrategy.nOfM", n_of_m, &COUNT, lines);
    }
    if let Some(approval) = step.tags.as_ref().and_then(|t| t.approval.as_ref()) {
        check(id, "approval.slaMs", approval.sla_ms, &TIMEOUT, lines);
    }
    if let StepConfig::Agent(agent) = &step.config {
        if let Some(config) = &agent.agent.config {
            config_lines(id, config, lines);
        }
    }
}

/// An agent's `config.model` that is not a model name, and its
/// `config.effort` that is not one of the efforts' names.
fn config_lines(id: &str, config: &Map<String, Value>, lines: &mut Vec<FlowNotRun>) {
    let shown = |value: &Value| match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    if let Some(model) = config.get("model") {
        if !model.as_str().is_some_and(is_model_name) {
            lines.push(config_line(
                id,
                format!(
                    "{id}'s config.model must be a model name, not {}.",
                    shown(model)
                ),
            ));
        }
    }
    if let Some(effort) = config.get("effort") {
        let known = effort
            .as_str()
            .is_some_and(|word| Effort::ALL.iter().any(|e| e.word() == word));
        if !known {
            lines.push(config_line(
                id,
                format!(
                    "{id}'s config.effort must be one of low, medium, high, xhigh, max, not {}.",
                    shown(effort)
                ),
            ));
        }
    }
}

fn config_line(step: &str, message: String) -> FlowNotRun {
    FlowNotRun {
        id: CONFIG_ID.to_owned(),
        step: Some(step.to_owned()),
        message,
    }
}

fn check(step: &str, field: &str, value: f64, range: &Range, lines: &mut Vec<FlowNotRun>) {
    let fits = value.is_finite()
        && value >= range.low
        && value <= range.high
        && (!range.whole || value.fract() == 0.0);
    if !fits {
        lines.push(FlowNotRun {
            id: NUMBER_ID.to_owned(),
            step: Some(step.to_owned()),
            message: format!(
                "{step}'s {field} must be {}, not {}.",
                range.words,
                js_number(value)
            ),
        });
    }
}

/// A number as JavaScript writes it: whole digits below 10^21 and at or
/// above 10^-6, an exponent with its sign past them (`1e+300`, `1e-7`).
pub(crate) fn js_number(n: f64) -> String {
    if n == 0.0 {
        return "0".to_owned();
    }
    let size = n.abs();
    if (1e-6..1e21).contains(&size) {
        return format!("{n}");
    }
    let written = format!("{n:e}");
    match written.split_once('e') {
        Some((digits, exponent)) if !exponent.starts_with('-') => {
            format!("{digits}e+{exponent}")
        }
        _ => written,
    }
}

#[cfg(test)]
mod tests {
    use super::js_number;

    #[test]
    fn numbers_are_written_as_javascript_writes_them() {
        let cases = [
            (1e300, "1e+300"),
            (2.5, "2.5"),
            (-5.0, "-5"),
            (1e9, "1000000000"),
            (1e21, "1e+21"),
            (1.5e-7, "1.5e-7"),
            (0.000_001, "0.000001"),
            (-0.0, "0"),
        ];
        for (n, want) in cases {
            assert_eq!(js_number(n), want, "{n}");
        }
    }
}
