//! The Flows pane's view model: one row per flow of the runtime the
//! Workspace shows, and per draft of a flow never saved, by id; and the
//! lines that say what the list leaves out.

use std::collections::{BTreeMap, BTreeSet};

use helmsmith_protocol::flow::{FlowList, FlowPlace, FlowSummary, FlowsKept, LISTED_STEPS};
use serde_json::Value;

use crate::keep::Draft;

/// The pane's text when there is no row.
pub const NO_FLOWS: &str = "No flows yet.";
/// The pane's line when flows are kept on the runtime, with no META.
pub const KEPT_ON_RUNTIME: &str =
    "Kept on this runtime only. Name a META repository to share flows.";
/// Beside a row's lamp, when this computer keeps a draft of it.
pub const UNSAVED_CHANGES: &str = "Unsaved changes";

/// What a row's lamp says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lamp {
    RunsHere,
    /// How many reasons it has not to run here; the reasons are in the
    /// flow's tab.
    CannotRun(u32),
    /// The first problem's sentence.
    NotValid(String),
    /// Its branch removes it, not merged yet: in place of a lamp.
    Deleted,
    /// A draft of a flow never saved: in place of a lamp.
    NotSaved,
}

impl Lamp {
    /// Its words.
    pub fn text(&self) -> String {
        match self {
            Lamp::RunsHere => "Runs here".to_owned(),
            Lamp::CannotRun(n) => format!("Cannot run here ({n})"),
            Lamp::NotValid(_) => "Not valid".to_owned(),
            Lamp::Deleted => "Deleted, not merged".to_owned(),
            Lamp::NotSaved => "Not saved yet".to_owned(),
        }
    }
}

/// One row of the pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowRow {
    pub id: String,
    /// The description's first line.
    pub description: Option<String>,
    pub place: String,
    pub lamp: Lamp,
    /// This computer keeps a draft of it.
    pub unsaved: bool,
    pub can_open: bool,
    pub can_delete: bool,
    pub can_open_pull_request: bool,
    /// The ids of its first steps, in the file's order: of the draft kept
    /// here when there is one, else as the list has them.
    pub steps: Vec<String>,
    /// How many steps it has.
    pub step_count: u32,
}

/// The pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowsVm {
    /// By id.
    pub rows: Vec<FlowRow>,
    /// Where flows are kept, how many are left out, and each file that
    /// could not be read.
    pub lines: Vec<String>,
}

/// Where a flow is kept, as a row and a tab say it.
pub fn place_text(id: &str, place: FlowPlace) -> String {
    match place {
        FlowPlace::Main => "main".to_owned(),
        FlowPlace::MainFetched => "main (fetched)".to_owned(),
        FlowPlace::Branch => format!("flows/{id} · Not merged"),
        FlowPlace::Runtime => "This runtime only".to_owned(),
    }
}

/// The pane for `list` and the drafts this computer keeps.
pub fn flows_vm(list: &FlowList, drafts: &BTreeMap<String, Draft>) -> FlowsVm {
    let listed: BTreeMap<&str, &FlowSummary> =
        list.flows.iter().map(|f| (f.id.as_str(), f)).collect();
    let ids: BTreeSet<&str> = listed
        .keys()
        .copied()
        .chain(drafts.keys().map(String::as_str))
        .collect();
    let rows = ids
        .into_iter()
        .map(|id| match listed.get(id) {
            Some(summary) => listed_row(summary, drafts.get(id)),
            None => draft_row(id, drafts.get(id)),
        })
        .collect();
    FlowsVm {
        rows,
        lines: lines(list),
    }
}

/// The ids of `flow`'s first [`LISTED_STEPS`] steps, in the file's order,
/// and how many steps it has, as the daemon lists them: a step without an
/// id is counted, not listed.
pub fn flow_steps(flow: &Value) -> (Vec<String>, u32) {
    let nodes = flow
        .get("nodes")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let steps = nodes
        .iter()
        .filter_map(|node| node.get("id").and_then(Value::as_str))
        .take(LISTED_STEPS)
        .map(str::to_owned)
        .collect();
    (steps, u32::try_from(nodes.len()).unwrap_or(u32::MAX))
}

fn listed_row(summary: &FlowSummary, draft: Option<&Draft>) -> FlowRow {
    let unsaved = draft.is_some();
    let (steps, step_count) = match draft {
        Some(draft) => flow_steps(&draft.flow),
        None => (summary.steps.clone(), summary.step_count),
    };
    let lamp = if summary.deleted {
        Lamp::Deleted
    } else if !summary.valid {
        Lamp::NotValid(summary.problem.clone().unwrap_or_default())
    } else if summary.not_run > 0 {
        Lamp::CannotRun(summary.not_run)
    } else {
        Lamp::RunsHere
    };
    FlowRow {
        id: summary.id.clone(),
        description: first_line(summary.description.as_deref()),
        place: place_text(&summary.id, summary.place),
        lamp,
        unsaved,
        // A deleted flow with a draft opens: its edits are never out of reach.
        can_open: !summary.deleted || unsaved,
        can_delete: !summary.deleted,
        can_open_pull_request: summary.place == FlowPlace::Branch,
        steps,
        step_count,
    }
}

/// A draft of a flow the list does not hold: never saved.
fn draft_row(id: &str, draft: Option<&Draft>) -> FlowRow {
    let description = draft.and_then(|d| d.flow.get("description").and_then(|v| v.as_str()));
    let (steps, step_count) = draft.map(|d| flow_steps(&d.flow)).unwrap_or_default();
    FlowRow {
        id: id.to_owned(),
        description: first_line(description),
        place: Lamp::NotSaved.text(),
        lamp: Lamp::NotSaved,
        unsaved: true,
        can_open: true,
        can_delete: true,
        can_open_pull_request: false,
        steps,
        step_count,
    }
}

fn first_line(text: Option<&str>) -> Option<String> {
    let line = text?.lines().next()?.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

fn lines(list: &FlowList) -> Vec<String> {
    let mut lines = Vec::new();
    if list.kept == FlowsKept::Runtime {
        lines.push(KEPT_ON_RUNTIME.to_owned());
    }
    match list.left_out {
        0 => {}
        1 => lines.push("1 more flow is not shown.".to_owned()),
        n => lines.push(format!("{n} more flows are not shown.")),
    }
    for unreadable in &list.unreadable {
        lines.push(format!("{}: {}", unreadable.file, unreadable.reason));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use helmsmith_protocol::flow::UnreadableFlow;
    use serde_json::json;

    fn summary(id: &str, place: FlowPlace) -> FlowSummary {
        FlowSummary {
            id: id.into(),
            description: None,
            place,
            branch: None,
            revision: "r1".into(),
            valid: true,
            problem: None,
            not_run: 0,
            deleted: false,
            read_only: false,
            steps: Vec::new(),
            step_count: 0,
        }
    }

    fn list(flows: Vec<FlowSummary>) -> FlowList {
        FlowList {
            flows,
            left_out: 0,
            unreadable: Vec::new(),
            kept: FlowsKept::Meta,
        }
    }

    fn draft() -> Draft {
        Draft::new(
            None,
            json!({ "description": "Made here.\nMore." }),
            Utc::now(),
        )
    }

    #[test]
    fn a_deleted_flow_with_edits_can_be_opened() {
        let mut deleted = summary("gone", FlowPlace::Branch);
        deleted.deleted = true;
        let none = flows_vm(&list(vec![deleted.clone()]), &BTreeMap::new());
        assert!(!none.rows[0].can_open, "with no draft it does not open");
        let drafts: BTreeMap<String, Draft> = [("gone".to_owned(), draft())].into();
        let vm = flows_vm(&list(vec![deleted]), &drafts);
        assert!(vm.rows[0].can_open, "its edits are never out of reach");
        assert!(vm.rows[0].unsaved);
        assert!(!vm.rows[0].can_delete);
    }

    #[test]
    fn rows_say_where_and_whether_they_run() {
        let mut fetched = summary("b-fetched", FlowPlace::MainFetched);
        fetched.not_run = 2;
        let mut branch = summary("c-branch", FlowPlace::Branch);
        branch.valid = false;
        branch.problem = Some("flows[0]: an edge to nowhere.".into());
        let runtime = summary("d-runtime", FlowPlace::Runtime);
        let mut deleted = summary("e-deleted", FlowPlace::Branch);
        deleted.deleted = true;
        let mut main = summary("a-main", FlowPlace::Main);
        main.description = Some("Review, then ship.\nSecond line.".into());
        let drafts: BTreeMap<String, Draft> = [("a-main".to_owned(), draft())].into();
        let vm = flows_vm(
            &list(vec![runtime, deleted, branch, fetched, main]),
            &drafts,
        );
        let said: Vec<(String, String, String, bool)> = vm
            .rows
            .iter()
            .map(|r| (r.id.clone(), r.place.clone(), r.lamp.text(), r.unsaved))
            .collect();
        assert_eq!(
            said,
            vec![
                ("a-main".into(), "main".into(), "Runs here".into(), true),
                (
                    "b-fetched".into(),
                    "main (fetched)".into(),
                    "Cannot run here (2)".into(),
                    false
                ),
                (
                    "c-branch".into(),
                    "flows/c-branch · Not merged".into(),
                    "Not valid".into(),
                    false
                ),
                (
                    "d-runtime".into(),
                    "This runtime only".into(),
                    "Runs here".into(),
                    false
                ),
                (
                    "e-deleted".into(),
                    "flows/e-deleted · Not merged".into(),
                    "Deleted, not merged".into(),
                    false
                ),
            ]
        );
        assert_eq!(
            vm.rows[0].description.as_deref(),
            Some("Review, then ship.")
        );
        assert_eq!(
            vm.rows[2].lamp,
            Lamp::NotValid("flows[0]: an edge to nowhere.".into())
        );
        let deleted = &vm.rows[4];
        assert!(!deleted.can_open && !deleted.can_delete && deleted.can_open_pull_request);
        assert!(vm.rows[2].can_open_pull_request && !vm.rows[0].can_open_pull_request);
    }

    #[test]
    fn a_draft_never_saved_has_a_row() {
        let drafts: BTreeMap<String, Draft> = [("new-one".to_owned(), draft())].into();
        let vm = flows_vm(&list(Vec::new()), &drafts);
        assert_eq!(
            vm.rows,
            vec![FlowRow {
                id: "new-one".into(),
                description: Some("Made here.".into()),
                place: "Not saved yet".into(),
                lamp: Lamp::NotSaved,
                unsaved: true,
                can_open: true,
                can_delete: true,
                can_open_pull_request: false,
                steps: Vec::new(),
                step_count: 0,
            }]
        );
    }

    #[test]
    fn lines_say_what_is_missing() {
        let mut flows = list(Vec::new());
        assert!(flows_vm(&flows, &BTreeMap::new()).lines.is_empty());
        flows.kept = FlowsKept::Runtime;
        flows.left_out = 1;
        flows.unreadable = vec![UnreadableFlow {
            file: "flows/Bad.flow.json".into(),
            reason: "A flow's id is lowercase letters, digits and hyphens, at most 63.".into(),
        }];
        assert_eq!(
            flows_vm(&flows, &BTreeMap::new()).lines,
            vec![
                KEPT_ON_RUNTIME.to_owned(),
                "1 more flow is not shown.".to_owned(),
                "flows/Bad.flow.json: A flow's id is lowercase letters, digits and hyphens, at most 63."
                    .to_owned(),
            ]
        );
        flows.left_out = 3;
        assert!(flows_vm(&flows, &BTreeMap::new())
            .lines
            .contains(&"3 more flows are not shown.".to_owned()));
    }
}
