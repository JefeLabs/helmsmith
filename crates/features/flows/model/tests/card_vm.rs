//! A flow's card: its steps, its lamp, where it is kept; and the Flows
//! view's listing: its cards and the lines over them.

use std::collections::BTreeMap;

use chrono::Utc;
use helmsmith_desktop_model::full_view_vm::{CardStatus, ItemCard};
use helmsmith_flows_model::card_vm::{
    flow_card, flows_listing, steps_line, FLOWS_EXPLAINER, LIST_FAILED, READING,
};
use helmsmith_flows_model::keep::Draft;
use helmsmith_flows_model::list_vm::{flows_vm, KEPT_ON_RUNTIME, UNSAVED_CHANGES};
use helmsmith_protocol::flow::{FlowList, FlowPlace, FlowSummary, FlowsKept};
use serde_json::json;

fn summary(id: &str, place: FlowPlace, steps: &[&str], count: u32) -> FlowSummary {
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
        steps: steps.iter().map(|s| (*s).to_owned()).collect(),
        step_count: count,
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

fn draft(nodes: &[&str]) -> Draft {
    let nodes: Vec<_> = nodes.iter().map(|id| json!({"id": id})).collect();
    Draft::new(
        None,
        json!({"description": "Made here.\nMore.", "nodes": nodes}),
        Utc::now(),
    )
}

fn status(text: &str, token: &'static str) -> Option<CardStatus> {
    Some(CardStatus {
        text: text.into(),
        token,
    })
}

fn card(row: &FlowSummary, drafts: &BTreeMap<String, Draft>) -> ItemCard {
    let vm = flows_vm(&list(vec![row.clone()]), drafts);
    flow_card(&vm.rows[0])
}

#[test]
fn the_steps_line_counts_and_cuts() {
    let ids = |ids: &[&str]| ids.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(steps_line(&[], 0), None);
    assert_eq!(steps_line(&ids(&["a"]), 1).as_deref(), Some("1 step: a"));
    assert_eq!(
        steps_line(&ids(&["a", "b"]), 2).as_deref(),
        Some("2 steps: a · b")
    );
    assert_eq!(
        steps_line(&ids(&["a", "b", "c", "d", "e", "f"]), 8).as_deref(),
        Some("8 steps: a · b · c · d · e · f · …")
    );
}

#[test]
fn a_card_says_its_steps_whether_it_runs_and_where_it_is_kept() {
    let none = BTreeMap::new();
    let mut runs = summary("review-and-ship", FlowPlace::Main, &["start", "review"], 2);
    runs.description = Some("Review, then ship.\nSecond line.".into());
    assert_eq!(
        card(&runs, &none),
        ItemCard {
            id: "review-and-ship".into(),
            name: "review-and-ship".into(),
            status: status("Runs here", "status-ok"),
            lines: vec![
                "2 steps: start · review".into(),
                "Review, then ship.".into(),
                "main".into(),
            ],
            opens: true,
            muted: false,
            pinned: false,
        }
    );

    let mut cannot = summary("a", FlowPlace::MainFetched, &[], 0);
    cannot.not_run = 2;
    let cannot = card(&cannot, &none);
    assert_eq!(cannot.status, status("Cannot run here (2)", "status-warn"));
    assert_eq!(cannot.lines, vec!["main (fetched)".to_owned()]);

    let mut invalid = summary("b", FlowPlace::Branch, &["s"], 1);
    invalid.valid = false;
    invalid.problem = Some("flows[0]: an edge to nowhere.".into());
    let invalid = card(&invalid, &none);
    assert_eq!(invalid.status, status("Not valid", "status-error"));
    assert_eq!(
        invalid.lines,
        vec!["1 step: s".to_owned(), "flows/b · Not merged".to_owned()]
    );

    let mut deleted = summary("c", FlowPlace::Branch, &[], 0);
    deleted.deleted = true;
    let deleted = card(&deleted, &none);
    assert_eq!(
        deleted.status,
        status("Deleted, not merged", "muted-foreground")
    );
    assert!(deleted.muted && !deleted.opens);

    let unsaved: BTreeMap<String, Draft> = [("d".to_owned(), draft(&["x"]))].into();
    let edited = card(&summary("d", FlowPlace::Runtime, &["x"], 1), &unsaved);
    assert_eq!(
        edited.lines.last().map(String::as_str),
        Some("This runtime only · Unsaved changes")
    );

    let never: BTreeMap<String, Draft> = [("new-one".to_owned(), draft(&["t"]))].into();
    let vm = flows_vm(&list(Vec::new()), &never);
    let new = flow_card(&vm.rows[0]);
    assert_eq!(new.status, status("Not saved yet", "muted-foreground"));
    assert_eq!(
        new.lines,
        vec!["1 step: t".to_owned(), "Made here.".to_owned()]
    );
    assert!(new.opens && !new.muted);
}

#[test]
fn a_draft_s_steps_are_its_own() {
    let drafts: BTreeMap<String, Draft> = [("a".to_owned(), draft(&["p", "q", "r"]))].into();
    let saved = summary("a", FlowPlace::Main, &["p"], 1);
    assert_eq!(
        card(&saved, &drafts).lines.first().map(String::as_str),
        Some("3 steps: p · q · r")
    );
    let mut nameless = draft(&["p"]);
    nameless.flow["nodes"] = json!([{"id": "p"}, {"kind": "gate"}, {"id": "q"}]);
    let drafts: BTreeMap<String, Draft> = [("a".to_owned(), nameless)].into();
    assert_eq!(
        card(&saved, &drafts).lines.first().map(String::as_str),
        Some("3 steps: p · q · …"),
        "a step without an id is counted, not listed"
    );
}

#[test]
fn the_listing_says_reading_failed_and_the_list_s_lines() {
    let drafts: BTreeMap<String, Draft> = [("kept".to_owned(), draft(&["t"]))].into();
    let reading = flows_listing(None, Some(&drafts), false);
    assert_eq!(reading.notes, vec![READING.to_owned()]);
    assert!(!reading.read && !reading.failed);
    assert_eq!(
        reading.items.iter().map(|c| &c.lines).collect::<Vec<_>>(),
        vec![&vec!["1 step: t".to_owned(), UNSAVED_CHANGES.to_owned()]],
        "before the list, a draft is listed by its own steps"
    );

    let mut flows = list(vec![summary("a", FlowPlace::Runtime, &[], 0)]);
    let no_drafts = flows_listing(Some(&flows), None, false);
    assert_eq!(no_drafts.notes, vec![READING.to_owned()]);
    assert!(!no_drafts.read);

    let failed = flows_listing(None, Some(&drafts), true);
    assert_eq!(failed.notes, vec![LIST_FAILED.to_owned()]);
    assert!(failed.failed);

    flows.kept = FlowsKept::Runtime;
    flows.left_out = 1;
    let read = flows_listing(Some(&flows), Some(&drafts), false);
    assert!(read.read && !read.failed);
    assert_eq!(
        read.notes,
        vec![
            KEPT_ON_RUNTIME.to_owned(),
            "1 more flow is not shown.".to_owned()
        ]
    );
    assert_eq!(
        read.items.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        ["a", "kept"]
    );
    assert!(FLOWS_EXPLAINER.starts_with("A flow sets out the steps agents take"));
}
