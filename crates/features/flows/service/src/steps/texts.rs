//! What a step agent reads: its part in the brief, and each turn's message.

use helmsmith_flow_spec::{AgentDef, NodeOutputContract, TaskStep};
use serde_json::Value;

use super::needs_you::NEEDS_YOU;
use crate::engine::StartReason;

/// The step's own words in its agent's brief, after the set's opening: its
/// part, what to end with for a JSON step, the `NEEDS YOU:` rule, then the
/// agent's `systemPrompt` as written.
pub(crate) fn step_append(flow_id: &str, title: &str, step: &TaskStep, agent: &AgentDef) -> String {
    let mut parts = vec![format!(
        "You are one of several agents working on parts of the intent \"{title}\", in the flow {flow_id}. Your part is the step {step} ({role}). Commit your work on your branch in each repository you change. Do not push, and do not open a pull request: the flow merges your branch and delivers the work.",
        step = step.id,
        role = agent.role,
    )];
    if let Some(NodeOutputContract::Json { schema }) = &step.output {
        parts.push(match schema {
            Some(schema) => format!(
                "When your part is done, end with one message that holds only JSON matching this schema, and nothing else: {}",
                compact(schema)
            ),
            None => "When your part is done, end with one message that holds only JSON, and nothing else.".to_owned(),
        });
    }
    parts.push(format!(
        "If you need the person to decide something before you can finish, end your message with one line that begins `{NEEDS_YOU}` and asks it. Do not write that line when your part is done."
    ));
    if let Some(prompt) = &agent.system_prompt {
        parts.push(prompt.clone());
    }
    parts.join(" ")
}

/// `value` as compact JSON.
fn compact(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

/// A first turn: the agent's part, a blank line, then the step's input.
pub(crate) fn first_turn(role: &str, input: &str) -> String {
    format!("Your part: {role}.\n\n{input}")
}

/// The message of an attempt's turn, by why it starts. A new agent's first
/// turn of a later attempt is its first turn, a blank line, then that
/// attempt's line.
pub(crate) fn turn_text(reason: &StartReason, role: &str, input: &str, new_agent: bool) -> String {
    let line = match reason {
        StartReason::First => return first_turn(role, input),
        StartReason::Retry { after } => {
            format!("Your last attempt at this step ended with {after}. Try again.")
        }
        StartReason::SentBack { payload } => {
            let mut lines = vec![format!(
                "Your work on this step was sent back. {}",
                payload.reason
            )];
            lines.extend(findings(payload.findings.as_ref()));
            if let Some(steering) = payload.steering.as_ref().filter(|s| !s.is_empty()) {
                lines.push(steering.clone());
            }
            lines.join("\n")
        }
        StartReason::Again => "The person asked for this step to be run again.".to_owned(),
    };
    if new_agent {
        format!("{}\n\n{line}", first_turn(role, input))
    } else {
        line
    }
}

/// Each finding's `message`, of a payload's findings (a list of objects).
fn findings(findings: Option<&Value>) -> Vec<String> {
    let Some(Value::Array(items)) = findings else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| item.get("message").and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}

/// `text`, ending with the run's guidance while there is any.
pub(crate) fn with_guidance(text: String, guidance: &[String]) -> String {
    if guidance.is_empty() {
        return text;
    }
    format!(
        "{text}\n\nGuidance from the person: {}",
        guidance.join("; ")
    )
}

/// The turn that asks a step agent to merge the run's branch into its own.
#[allow(dead_code)]
pub(crate) fn merge_request(branch: &str, repository: &str) -> String {
    format!("Merge {branch} into your branch in {repository}, resolve the conflicts, and commit.")
}

#[cfg(test)]
mod tests {
    use helmsmith_flow_spec::check::check_flow;
    use helmsmith_flow_spec::run::RejectionPayload;
    use helmsmith_flow_spec::StepConfig;
    use serde_json::json;

    use super::*;
    use crate::engine::testing::{agent, flow, seq, trigger, with};

    const BRIEF: &str = "You are one of several agents working on parts of the intent \"Show applicants' hometowns\", in the flow demo. Your part is the step a (Builder). Commit your work on your branch in each repository you change. Do not push, and do not open a pull request: the flow merges your branch and delivers the work.";
    const ASKS: &str = "If you need the person to decide something before you can finish, end your message with one line that begins `NEEDS YOU:` and asks it. Do not write that line when your part is done.";

    /// The step `a` of a flow made of `step`, and its agent.
    fn step_of(step: Value) -> (TaskStep, AgentDef) {
        let checked = check_flow(&flow(vec![trigger("t"), step], vec![seq("t", "a")]), "x")
            .unwrap_or_else(|e| panic!("the test's flow is not valid: {e}"));
        let node = checked.flow().nodes[1].clone();
        let StepConfig::Agent(def) = &node.config else {
            panic!("not an agent step");
        };
        let def = def.agent.clone();
        (node, def)
    }

    fn append_of(step: Value) -> String {
        let (node, def) = step_of(step);
        step_append("demo", "Show applicants' hometowns", &node, &def)
    }

    #[test]
    fn the_step_append_is_the_design_s_words() {
        assert_eq!(append_of(agent("a")), format!("{BRIEF} {ASKS}"));
    }

    #[test]
    fn a_json_step_is_told_its_schema() {
        let schema = json!({"type": "object", "required": ["ok"]});
        let with_schema = with(
            agent("a"),
            "output",
            json!({"kind": "json", "schema": schema}),
        );
        assert_eq!(
            append_of(with_schema),
            format!("{BRIEF} When your part is done, end with one message that holds only JSON matching this schema, and nothing else: {{\"type\":\"object\",\"required\":[\"ok\"]}} {ASKS}")
        );
        let bare = with(agent("a"), "output", json!({"kind": "json"}));
        assert_eq!(
            append_of(bare),
            format!("{BRIEF} When your part is done, end with one message that holds only JSON, and nothing else. {ASKS}")
        );
    }

    #[test]
    fn the_system_prompt_follows_the_flow_s_words() {
        let mut step = agent("a");
        step["config"]["agent"]["systemPrompt"] = json!("Keep the public API stable.");
        assert_eq!(
            append_of(step.clone()),
            format!("{BRIEF} {ASKS} Keep the public API stable.")
        );
        let json_step = with(step, "output", json!({"kind": "json"}));
        let append = append_of(json_step);
        let schema_at = append.find("When your part is done").unwrap_or(usize::MAX);
        assert!(append.find(BRIEF) < Some(schema_at));
        assert!(schema_at < append.find(ASKS).unwrap_or(0));
        assert!(append.ends_with("Keep the public API stable."));
    }

    #[test]
    fn the_needs_you_sentence_is_made_from_the_constant() {
        assert!(append_of(agent("a")).contains(&format!("`{NEEDS_YOU}`")));
    }

    #[test]
    fn each_turn_text_is_the_plan_s() {
        let payload = RejectionPayload {
            reason: "review not ok".into(),
            steering: Some("keep it short".into()),
            findings: Some(json!([{"message": "the API changed"}, {"message": "no test"}])),
            attempt: 1.0,
        };
        let retry = StartReason::Retry {
            after: "AgentStopped".into(),
        };
        let back = StartReason::SentBack { payload };
        let first = "Your part: Builder.\n\nDo the thing.";
        let cases: [(&StartReason, bool, String); 8] = [
            (&StartReason::First, false, first.to_owned()),
            (&StartReason::First, true, first.to_owned()),
            (
                &retry,
                false,
                "Your last attempt at this step ended with AgentStopped. Try again.".to_owned(),
            ),
            (
                &retry,
                true,
                format!("{first}\n\nYour last attempt at this step ended with AgentStopped. Try again."),
            ),
            (
                &back,
                false,
                "Your work on this step was sent back. review not ok\nthe API changed\nno test\nkeep it short".to_owned(),
            ),
            (
                &back,
                true,
                format!("{first}\n\nYour work on this step was sent back. review not ok\nthe API changed\nno test\nkeep it short"),
            ),
            (
                &StartReason::Again,
                false,
                "The person asked for this step to be run again.".to_owned(),
            ),
            (
                &StartReason::Again,
                true,
                format!("{first}\n\nThe person asked for this step to be run again."),
            ),
        ];
        for (reason, new_agent, want) in cases {
            assert_eq!(
                turn_text(reason, "Builder", "Do the thing.", new_agent),
                want,
                "{reason:?} {new_agent}"
            );
        }
        assert_eq!(
            with_guidance("Go.".into(), &["notes: keep the API stable".to_owned()]),
            "Go.\n\nGuidance from the person: notes: keep the API stable"
        );
        assert_eq!(
            with_guidance("Go.".into(), &["a: 1".to_owned(), "b: 2".to_owned()]),
            "Go.\n\nGuidance from the person: a: 1; b: 2"
        );
        assert_eq!(with_guidance("Go.".into(), &[]), "Go.");
        assert_eq!(
            merge_request("intent/show-hometowns", "shop-web"),
            "Merge intent/show-hometowns into your branch in shop-web, resolve the conflicts, and commit."
        );
    }
}
