//! One flow file read as a flow: its size, its JSON, whether this build
//! understands every part of it, flow-spec's checks, its id, and what of it
//! will not run on this runtime. Each flow is checked alone.

use helmsmith_flow_spec::check::check_flow;
use helmsmith_flow_spec::run_table::{not_run_here, Programs};
use helmsmith_protocol::flow::{FlowNotRun, FlowProblem};
use serde_json::Value;

use crate::id::{FlowId, MAX_FILE_BYTES};

/// The fields a flow file may hold at its top, as flow-spec's `FlowDef`
/// names them.
pub(crate) const FLOW_FIELDS: [&str; 7] = [
    "description",
    "edges",
    "id",
    "kind",
    "nodes",
    "output",
    "version",
];
/// The step kinds flow-spec's `StepKind` names.
pub(crate) const STEP_KINDS: [&str; 8] = [
    "agent",
    "gate",
    "publish",
    "script",
    "subflow",
    "tool",
    "transform",
    "trigger",
];

/// Why a file is not shown as a flow.
pub(crate) const TOO_LARGE: &str = "The file is larger than 512 KB.";

/// A file read as a flow.
#[derive(Debug, Clone)]
pub(crate) struct Assessed {
    pub(crate) flow: Value,
    pub(crate) description: Option<String>,
    pub(crate) problem: Option<FlowProblem>,
    pub(crate) not_run: Vec<FlowNotRun>,
    /// This build does not understand part of it: shown, never changed.
    pub(crate) read_only: bool,
}

/// `bytes` read as the flow kept as `id`: the size, then JSON, then whether
/// this build understands each part of it ([`not_understood`]), then
/// flow-spec's checks with the label `<id>.flow.json` (the step and
/// connection limits among them), then the id rule, then what will not run
/// here.
///
/// # Errors
///
/// The reason the file is not a flow at all: too large, or not JSON.
pub(crate) fn assess(id: &FlowId, bytes: &[u8], programs: &Programs) -> Result<Assessed, String> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(TOO_LARGE.to_owned());
    }
    let flow: Value = serde_json::from_slice(bytes).map_err(|e| format!("Not JSON: {e}"))?;
    let description = flow
        .get("description")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let mut assessed = Assessed {
        flow,
        description,
        problem: None,
        not_run: Vec::new(),
        read_only: false,
    };
    if let Some(problem) = not_understood(&assessed.flow) {
        assessed.problem = Some(problem);
        assessed.read_only = true;
        return Ok(assessed);
    }
    let checked = match check_flow(&assessed.flow, &id.file_name()) {
        Ok(checked) => checked,
        Err(e) => {
            assessed.problem = Some(FlowProblem {
                path: e.path,
                message: e.message,
            });
            return Ok(assessed);
        }
    };
    if checked.flow().id != id.as_str() {
        assessed.problem = Some(FlowProblem {
            path: "flows[0].id".to_owned(),
            message: format!(
                "This flow's id is {}, but its file is {}.",
                checked.flow().id,
                id.file_name()
            ),
        });
        return Ok(assessed);
    }
    assessed.not_run = not_run_here(&checked, programs)
        .into_iter()
        .map(|n| FlowNotRun {
            id: n.id.as_str().to_owned(),
            step: n.step,
            message: n.message,
        })
        .collect();
    Ok(assessed)
}

/// The first part of `flow` this build does not understand, which a newer
/// Helmsmith may have written: a field at its top that is not in
/// [`FLOW_FIELDS`] (fields in byte order), then a step whose `kind` is a
/// string not in [`STEP_KINDS`] (steps in order). Anything else wrong is
/// flow-spec's to refuse.
pub(crate) fn not_understood(flow: &Value) -> Option<FlowProblem> {
    let top = flow.as_object()?;
    let mut fields: Vec<&String> = top.keys().collect();
    fields.sort();
    if let Some(field) = fields
        .into_iter()
        .find(|f| !FLOW_FIELDS.contains(&f.as_str()))
    {
        return Some(FlowProblem {
            path: format!("flows[0].{field}"),
            message: format!(
                "This Helmsmith does not understand part of this flow (it may be from a newer one): the field {field}. It is shown here and never changed."
            ),
        });
    }
    let steps = top.get("nodes").and_then(Value::as_array)?;
    steps.iter().enumerate().find_map(|(n, step)| {
        let kind = step.get("kind")?.as_str()?;
        (!STEP_KINDS.contains(&kind)).then(|| FlowProblem {
            path: format!("flows[0].nodes[{n}].kind"),
            message: format!(
                "This Helmsmith does not understand part of this flow (it may be from a newer one): the step kind {kind}. It is shown here and never changed."
            ),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use helmsmith_flow_spec::{FlowDef, FlowKind, FlowOutputContract, StepKind};
    use serde_json::json;

    /// Every variant named, with no `_` arm: a kind added to flow-spec
    /// fails to compile here until [`STEP_KINDS`] follows.
    fn wire(kind: StepKind) -> &'static str {
        match kind {
            StepKind::Agent => "agent",
            StepKind::Tool => "tool",
            StepKind::Script => "script",
            StepKind::Transform => "transform",
            StepKind::Gate => "gate",
            StepKind::Subflow => "subflow",
            StepKind::Trigger => "trigger",
            StepKind::Publish => "publish",
        }
    }

    #[test]
    fn the_fields_are_flow_spec_s() {
        // Every field set: a field added to FlowDef fails to compile here.
        let every = FlowDef {
            id: "a".into(),
            version: Some("1".into()),
            description: Some("d".into()),
            kind: Some(FlowKind::Work),
            output: Some(FlowOutputContract::AgentText {}),
            nodes: vec![],
            edges: vec![],
        };
        let written = serde_json::to_value(&every).unwrap();
        let mut keys: Vec<&str> = written
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, FLOW_FIELDS);
    }

    #[test]
    fn the_step_kinds_are_flow_spec_s() {
        let all = [
            StepKind::Agent,
            StepKind::Tool,
            StepKind::Script,
            StepKind::Transform,
            StepKind::Gate,
            StepKind::Subflow,
            StepKind::Trigger,
            StepKind::Publish,
        ];
        let mut names: Vec<&str> = all.into_iter().map(wire).collect();
        names.sort_unstable();
        assert_eq!(names, STEP_KINDS);
        for kind in all {
            let read: StepKind = serde_json::from_value(json!(wire(kind))).unwrap();
            assert_eq!(read, kind);
        }
    }

    #[test]
    fn the_first_unknown_is_the_one_reported() {
        let flow = json!({"zeta": 1, "alpha": 2, "id": "a", "nodes": [
            {"id": "t", "kind": "trigger"}, {"id": "x", "kind": "wait"}, {"id": "y", "kind": "sleep"}]});
        assert_eq!(not_understood(&flow).unwrap().path, "flows[0].alpha");
        let flow = json!({"id": "a", "nodes": [
            {"id": "t", "kind": "trigger"}, {"id": "x", "kind": "wait"}, {"id": "y", "kind": "sleep"}]});
        assert_eq!(
            not_understood(&flow).unwrap().path,
            "flows[0].nodes[1].kind"
        );
        // A kind that is not a string is flow-spec's to refuse.
        let flow = json!({"id": "a", "nodes": [{"id": "t", "kind": 7}]});
        assert_eq!(not_understood(&flow), None);
    }
}
