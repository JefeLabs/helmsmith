//! A new flow: its id checked, and its start, one of four flow files kept
//! in `templates/`, with the id replaced. Also a copy of a flow under
//! another id.

use std::collections::BTreeMap;

use helmsmith_protocol::flow::{is_flow_id, FlowList, FLOW_ID_SENTENCE};
use serde_json::{json, Value};

use crate::keep::Draft;

/// What a new flow starts as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// A trigger alone.
    Empty,
    /// An agent implements, another reviews, and a gate sends it back.
    ImplementAndReview,
    /// A plan, two parts side by side, joined, then a review.
    PartsInParallel,
    /// The flow designer's own sample.
    Sample,
}

impl Start {
    /// Each start, in the order New flow offers them.
    pub const ALL: [Start; 4] = [
        Start::Empty,
        Start::ImplementAndReview,
        Start::PartsInParallel,
        Start::Sample,
    ];

    /// Its name in New flow.
    pub fn label(self) -> &'static str {
        match self {
            Start::Empty => "Empty",
            Start::ImplementAndReview => "Implement and review",
            Start::PartsInParallel => "Parts in parallel",
            Start::Sample => "The designer's sample",
        }
    }

    fn template(self) -> &'static str {
        match self {
            Start::Empty => include_str!("../templates/empty.flow.json"),
            Start::ImplementAndReview => {
                include_str!("../templates/implement-and-review.flow.json")
            }
            Start::PartsInParallel => include_str!("../templates/parts-in-parallel.flow.json"),
            Start::Sample => include_str!("../templates/review-and-ship.flow.json"),
        }
    }
}

/// The sentence for an id that is already taken.
pub fn taken_sentence(id: &str) -> String {
    format!("A flow named {id} is already here.")
}

/// Whether `id` may name a new flow.
///
/// # Errors
/// The id rule's sentence, or `A flow named {id} is already here.` (a
/// listed flow, deleted ones excepted, or a draft).
pub fn check_new_id(
    id: &str,
    list: &FlowList,
    drafts: &BTreeMap<String, Draft>,
) -> Result<(), String> {
    if !is_flow_id(id) {
        return Err(FLOW_ID_SENTENCE.to_owned());
    }
    let listed = list.flows.iter().any(|f| f.id == id && !f.deleted);
    if listed || drafts.contains_key(id) {
        return Err(taken_sentence(id));
    }
    Ok(())
}

/// A new flow `id`, from `start`.
pub fn new_flow(id: &str, start: Start) -> Value {
    let flow = serde_json::from_str(start.template()).unwrap_or_else(|_| {
        // The templates are this crate's own files, read by its tests: a
        // start that cannot be read is the empty flow.
        tracing::error!(start = start.label(), "a flow start could not be read");
        json!({
            "nodes": [{ "id": "start", "kind": "trigger", "config": { "kind": "manual" } }],
            "edges": []
        })
    });
    copy_of(id, &flow)
}

/// `flow` under the id `id`; its other keys as they are, in their order.
pub fn copy_of(id: &str, flow: &Value) -> Value {
    let mut copy = flow.clone();
    if let Some(object) = copy.as_object_mut() {
        object.insert("id".to_owned(), Value::String(id.to_owned()));
    }
    copy
}

#[cfg(test)]
mod tests {
    use super::*;
    use helmsmith_flow_spec::check::check_flow;
    use helmsmith_flow_spec::run_table::{not_run_here, Program, Programs};
    use helmsmith_protocol::flow::{FlowPlace, FlowSummary, FlowsKept};

    fn list(ids: &[(&str, bool)]) -> FlowList {
        FlowList {
            flows: ids
                .iter()
                .map(|(id, deleted)| FlowSummary {
                    id: (*id).into(),
                    description: None,
                    place: FlowPlace::Main,
                    branch: None,
                    revision: "r1".into(),
                    valid: true,
                    problem: None,
                    not_run: 0,
                    deleted: *deleted,
                    read_only: false,
                    steps: Vec::new(),
                    step_count: 0,
                })
                .collect(),
            left_out: 0,
            unreadable: Vec::new(),
            kept: FlowsKept::Meta,
        }
    }

    #[test]
    fn each_start_passes_the_checks() {
        let both = Programs {
            on_this_runtime: vec![Program::ClaudeCode, Program::Agy],
        };
        for start in Start::ALL {
            let flow = new_flow("made-here", start);
            assert_eq!(flow["id"], json!("made-here"), "{}", start.label());
            let checked =
                check_flow(&flow, "made-here").unwrap_or_else(|e| panic!("{}: {e}", start.label()));
            if start != Start::Sample {
                let reasons: Vec<String> = not_run_here(&checked, &both)
                    .into_iter()
                    .map(|n| n.message)
                    .collect();
                assert!(reasons.is_empty(), "{}: {reasons:?}", start.label());
            }
        }
    }

    #[test]
    fn the_sample_s_agents_read_claude_sdk_and_cannot_run_here() {
        let both = Programs {
            on_this_runtime: vec![Program::ClaudeCode, Program::Agy],
        };
        let flow = new_flow("made-here", Start::Sample);
        let checked = check_flow(&flow, "made-here").unwrap_or_else(|e| panic!("{e}"));
        assert!(!not_run_here(&checked, &both).is_empty());
    }

    #[test]
    fn a_new_id_follows_the_rule_and_is_not_taken() {
        let drafts = BTreeMap::new();
        let listed = list(&[("review-and-ship", false)]);
        assert_eq!(
            check_new_id("Review", &listed, &drafts),
            Err(FLOW_ID_SENTENCE.to_owned())
        );
        assert_eq!(
            check_new_id("review-and-ship", &listed, &drafts),
            Err("A flow named review-and-ship is already here.".to_owned())
        );
        assert_eq!(check_new_id("other", &listed, &drafts), Ok(()));
    }

    #[test]
    fn a_draft_s_id_is_taken() {
        let mut drafts = BTreeMap::new();
        drafts.insert(
            "draft-only".to_owned(),
            Draft::new(None, json!({}), chrono::Utc::now()),
        );
        assert!(check_new_id("draft-only", &list(&[]), &drafts).is_err());
    }

    #[test]
    fn a_deleted_flow_s_id_may_be_used_again() {
        let listed = list(&[("gone", true)]);
        assert_eq!(check_new_id("gone", &listed, &BTreeMap::new()), Ok(()));
    }

    #[test]
    fn a_copy_has_the_new_id_and_the_keys_in_their_order() {
        let flow: Value = serde_json::from_str(r#"{"kind":"work","id":"a","nodes":[],"edges":[]}"#)
            .unwrap_or_else(|e| panic!("{e}"));
        let copy = copy_of("a-copy", &flow);
        assert_eq!(
            serde_json::to_string(&copy).unwrap_or_default(),
            r#"{"kind":"work","id":"a-copy","nodes":[],"edges":[]}"#
        );
    }
}
