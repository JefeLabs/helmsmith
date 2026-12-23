//! The rules of a flow's tab, one test per rule: what the editor does with
//! each input, through a small driver that plays the page and the daemon.
//! Flows are made up: `review-and-ship` and its versions A, B, C.

use chrono::{DateTime, FixedOffset, Utc};
use helmsmith_flows_model::editor::{
    texts, BannerAction, Effect, FlowEditor, Input, Refusal, FLOW_CHANGED, FLOW_NOT_FOUND,
    FLOW_REPLACE_NEEDED,
};
use helmsmith_flows_model::keep::{Draft, Saved};
use helmsmith_protocol::flow::{FlowNotRun, FlowPlace, FlowProblem, FlowRecord, SaveFlowRequest};
use helmsmith_protocol::flow_page::{FlowLayout, FlowPageEvent, FlowPageMessage, FlowPoint};
use serde_json::{json, Value};

const ID: &str = "review-and-ship";

fn now() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339("2026-12-21T10:00:00Z")
        .unwrap_or_else(|e| panic!("a time: {e}"))
        .with_timezone(&Utc)
}

fn version(steps: &[&str]) -> Value {
    let nodes: Vec<Value> = steps
        .iter()
        .map(|id| json!({ "id": id, "kind": "agent", "config": {} }))
        .collect();
    json!({ "id": ID, "nodes": nodes, "edges": [] })
}

#[allow(non_snake_case)]
fn A() -> Value {
    version(&["start"])
}
#[allow(non_snake_case)]
fn B() -> Value {
    version(&["start", "build"])
}
#[allow(non_snake_case)]
fn C() -> Value {
    version(&["start", "review"])
}

fn record(revision: &str, flow: Value) -> FlowRecord {
    FlowRecord {
        flow,
        place: FlowPlace::Main,
        branch: None,
        revision: revision.into(),
        problem: None,
        not_run: Vec::new(),
        read_only: false,
    }
}

fn draft(base: Option<(&str, Value)>, flow: Value) -> Draft {
    Draft::new(
        base.map(|(revision, flow)| Saved {
            revision: revision.into(),
            flow,
        }),
        flow,
        now(),
    )
}

fn open_event(round: u64, flow: Value) -> FlowPageEvent {
    FlowPageEvent::Open {
        round,
        flow,
        layout: FlowLayout::new(),
        read_only: false,
    }
}

fn request(flow: Value, revision: &str) -> SaveFlowRequest {
    SaveFlowRequest {
        flow,
        base_revision: Some(revision.into()),
        replace: false,
    }
}

fn flow_message(round: u64, flow: Value) -> FlowPageMessage {
    FlowPageMessage::Flow {
        round,
        flow,
        ask: None,
        unapplied: false,
    }
}

fn refusal(code: &str, message: &str) -> Refusal {
    Refusal {
        code: Some(code.into()),
        message: message.into(),
    }
}

/// The editor, and what the driver saw of it: the last draft kept, the
/// last ask and read asked for, the flow the person has.
struct Driver {
    editor: FlowEditor,
    drafts: Vec<Option<Draft>>,
    ask: Option<u64>,
    read: u64,
    flow: Value,
}

impl Driver {
    fn new() -> Self {
        Self {
            editor: FlowEditor::new(ID.into()),
            drafts: Vec::new(),
            ask: None,
            read: 0,
            flow: Value::Null,
        }
    }

    fn apply(&mut self, input: Input) -> Vec<Effect> {
        let out = self.editor.apply(input, now());
        for effect in &out {
            match effect {
                Effect::KeepDraft(draft) => self.drafts.push(draft.clone()),
                Effect::WaitFor { ask } => self.ask = Some(*ask),
                Effect::Read { read } => self.read = *read,
                Effect::ToPage(FlowPageEvent::Open { flow, .. }) => self.flow = flow.clone(),
                _ => {}
            }
        }
        out
    }

    fn round(&self) -> u64 {
        self.editor.round()
    }

    fn vm(&self) -> helmsmith_flows_model::editor::EditorVm {
        self.editor
            .vm_in(&FixedOffset::east_opt(0).unwrap_or_else(|| panic!("UTC")))
    }

    /// The person edits the flow on the page.
    fn edit(&mut self, flow: Value) -> Vec<Effect> {
        self.flow = flow.clone();
        let round = self.round();
        self.apply(Input::PageSaid(flow_message(round, flow)))
    }

    fn typing(&mut self, text: Option<&str>) -> Vec<Effect> {
        let round = self.round();
        self.apply(Input::PageSaid(FlowPageMessage::Typing {
            round,
            text: text.map(str::to_owned),
        }))
    }

    /// The page answers the waiting ask with `flow`.
    fn answer_ask(&mut self, flow: Value, unapplied: bool) -> Vec<Effect> {
        let ask = self.ask.unwrap_or_else(|| panic!("no ask waits"));
        let round = self.round();
        self.apply(Input::PageSaid(FlowPageMessage::Flow {
            round,
            flow,
            ask: Some(ask),
            unapplied,
        }))
    }

    /// Save asked, and answered by the page with the person's flow: the
    /// request sent.
    fn save(&mut self) -> SaveFlowRequest {
        let asked = self.apply(Input::Save);
        assert!(
            matches!(
                asked.as_slice(),
                [
                    Effect::ToPage(FlowPageEvent::Ask { .. }),
                    Effect::WaitFor { .. }
                ]
            ),
            "{asked:?}"
        );
        let flow = self.flow.clone();
        let out = self.answer_ask(flow, false);
        out.into_iter()
            .find_map(|effect| match effect {
                Effect::Save(request) => Some(request),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no save was sent"))
    }

    /// The flow read again, the daemon answering `answer`.
    fn read_again_with(&mut self, answer: Result<FlowRecord, Refusal>) -> Vec<Effect> {
        let asked = self.apply(Input::ReadAgain);
        assert_eq!(asked, vec![Effect::Read { read: self.read }]);
        let read = self.read;
        self.apply(Input::Read { read, answer })
    }

    fn read_again(&mut self, record: FlowRecord) -> Vec<Effect> {
        self.read_again_with(Ok(record))
    }

    /// The last draft kept that was not emptied.
    fn last_draft(&self) -> Draft {
        self.drafts
            .last()
            .cloned()
            .flatten()
            .unwrap_or_else(|| panic!("no draft is kept"))
    }
}

/// The tab of a flow with no draft, opened from `record`.
fn open(record: FlowRecord) -> Driver {
    open_with(record, None)
}

fn open_with(record: FlowRecord, kept: Option<Draft>) -> Driver {
    let mut d = Driver::new();
    assert_eq!(d.apply(Input::PageReady), vec![]);
    assert_eq!(
        d.apply(Input::Kept {
            draft: kept,
            layout: FlowLayout::new()
        }),
        vec![]
    );
    d.read_again(record);
    d
}

fn saves(out: &[Effect]) -> Vec<SaveFlowRequest> {
    out.iter()
        .filter_map(|e| match e {
            Effect::Save(request) => Some(request.clone()),
            _ => None,
        })
        .collect()
}

// ------------------------------------------------------- the four of focus

#[test]
fn an_own_save_s_echo_is_no_conflict() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    assert_eq!(e.save(), request(B(), "r1"));
    assert_eq!(e.apply(Input::ReadAgain), vec![]); // flows_changed before the answer
    let after = e.apply(Input::Saved(Ok(record("r2", B()))));
    assert_eq!(
        after,
        vec![Effect::KeepDraft(None), Effect::Read { read: 2 }]
    );
    assert_eq!(
        e.apply(Input::Read {
            read: 2,
            answer: Ok(record("r2", B()))
        }),
        vec![]
    );
    assert!(!e.vm().unsaved && e.vm().banner.is_none());
}

#[test]
fn a_moved_revision_with_the_same_flow_is_taken_quietly() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    assert_eq!(e.read_again(record("r9", A())), vec![]);
    assert!(e.vm().banner.is_none() && e.vm().unsaved);
    assert_eq!(e.save().base_revision.as_deref(), Some("r9"));
}

#[test]
fn the_same_flow_in_other_numbers_is_not_an_edit() {
    let came = json!({ "id": ID, "nodes": [], "edges": [], "slaMs": 1.0 });
    let mut e = open(record("r1", came));
    let said = json!({ "id": ID, "nodes": [], "edges": [], "slaMs": 1 });
    assert_eq!(e.edit(said), vec![]);
    assert!(!e.vm().unsaved);
    assert!(e.drafts.is_empty());
}

#[test]
fn text_that_is_not_applied_stops_a_save_and_the_first_close() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.apply(Input::Save);
    assert!(saves(&e.answer_ask(B(), true)).is_empty());
    assert_eq!(e.vm().problem.as_deref(), Some(texts::UNAPPLIED));
    let asked = e.apply(Input::Close);
    assert!(matches!(
        asked.first(),
        Some(Effect::ToPage(FlowPageEvent::Ask { .. }))
    ));
    assert_eq!(e.answer_ask(B(), true), vec![]);
    assert_eq!(e.apply(Input::Close), vec![Effect::CloseTab]);
    assert_eq!(e.last_draft().flow, B());
}

// ------------------------------------------------------------ the page

#[test]
fn the_page_ready_opens_the_flow_as_the_person_has_it() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.apply(Input::PageEnded { for_good: false });
    assert_eq!(
        e.apply(Input::PageReady),
        vec![Effect::ToPage(open_event(2, B()))]
    );
}

#[test]
fn a_reopen_shows_a_standing_conflict_again() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.read_again(record("r2", C()));
    e.apply(Input::PageEnded { for_good: false });
    assert_eq!(
        e.apply(Input::PageReady),
        vec![
            Effect::ToPage(open_event(2, B())),
            Effect::ToPage(FlowPageEvent::Compare {
                round: 2,
                mine: B(),
                saved: C()
            })
        ]
    );
}

#[test]
fn positions_of_another_round_are_dropped() {
    let mut e = open(record("r1", A()));
    let layout: FlowLayout = [("start".to_owned(), FlowPoint { x: 1.0, y: 2.0 })]
        .into_iter()
        .collect();
    assert_eq!(
        e.apply(Input::PageSaid(FlowPageMessage::Layout {
            round: 9,
            layout: layout.clone()
        })),
        vec![]
    );
    assert_eq!(
        e.apply(Input::PageSaid(FlowPageMessage::Layout {
            round: 1,
            layout: layout.clone()
        })),
        vec![Effect::KeepLayout(layout.clone())]
    );
    e.apply(Input::PageEnded { for_good: false });
    assert_eq!(
        e.apply(Input::PageReady),
        vec![Effect::ToPage(FlowPageEvent::Open {
            round: 2,
            flow: A(),
            layout,
            read_only: false
        })]
    );
}

#[test]
fn an_edit_of_the_round_before_a_reopen_is_shown_as_a_conflict() {
    let mut e = open(record("r1", A()));
    e.read_again(record("r2", C())); // nothing unsaved: C opens as round 2
    assert_eq!(e.round(), 2);
    let out = e.apply(Input::PageSaid(flow_message(1, B()))); // the person's edit of round 1, late
    assert!(out.contains(&Effect::ToPage(FlowPageEvent::Compare {
        round: 2,
        mine: B(),
        saved: C()
    })));
    assert_eq!(
        e.last_draft().base.map(|b| b.revision).as_deref(),
        Some("r1")
    );
    assert!(!e.vm().can_save);
}

#[test]
fn an_older_round_s_message_or_an_unchanged_late_one_is_nothing() {
    let mut e = open(record("r1", A()));
    e.read_again(record("r2", C()));
    e.read_again(record("r3", B()));
    assert_eq!(e.apply(Input::PageSaid(flow_message(1, A()))), vec![]);
    assert_eq!(e.apply(Input::PageSaid(flow_message(2, C()))), vec![]);
    assert!(!e.vm().unsaved);
}

#[test]
fn a_changed_flow_is_kept_and_an_unchanged_one_empties_the_draft() {
    let mut e = open(record("r1", A()));
    assert_eq!(
        e.edit(B()),
        vec![Effect::KeepDraft(Some(draft(Some(("r1", A())), B())))]
    );
    assert!(e.vm().unsaved);
    assert_eq!(e.vm().title, "Flow: review-and-ship •");
    assert_eq!(e.edit(A()), vec![Effect::KeepDraft(None)]);
    assert_eq!(e.vm().title, "Flow: review-and-ship");
}

#[test]
fn a_change_clears_a_refused_save_s_problem() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.save();
    e.apply(Input::Saved(Err(refusal(
        "invalid_flow",
        "A step's id is used twice.",
    ))));
    assert_eq!(
        e.vm().problem.as_deref(),
        Some("A step's id is used twice.")
    );
    e.edit(C());
    assert_eq!(e.vm().problem, None);
}

#[test]
fn typed_text_is_kept_also_when_the_flow_is_the_base() {
    let mut e = open(record("r1", A()));
    let out = e.typing(Some("{ \"half\": "));
    let mut expected = draft(Some(("r1", A())), A());
    expected.typed = Some("{ \"half\": ".into());
    assert_eq!(out, vec![Effect::KeepDraft(Some(expected))]);
    assert_eq!(e.typing(None), vec![Effect::KeepDraft(None)]);
}

#[test]
fn a_page_that_ends_loses_no_edit() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    assert_eq!(e.apply(Input::PageEnded { for_good: false }), vec![]);
    assert_eq!(e.last_draft().flow, B());
    assert_eq!(
        e.apply(Input::PageReady),
        vec![Effect::ToPage(open_event(2, B()))]
    );
    assert!(e.vm().unsaved);
    e.apply(Input::PageEnded { for_good: true });
    // No ask to a page that is gone.
    assert_eq!(e.apply(Input::Save), vec![Effect::Save(request(B(), "r1"))]);
}

#[test]
fn a_page_gone_for_good_says_so_and_still_copies_and_closes() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.apply(Input::PageEnded { for_good: true });
    assert_eq!(
        e.vm().banner.map(|b| b.text),
        Some(texts::STOPPED.to_owned())
    );
    assert_eq!(e.apply(Input::PageReady), vec![]);
    assert_eq!(
        e.apply(Input::Copy),
        vec![Effect::HandOver {
            flow: B(),
            layout: FlowLayout::new()
        }]
    );
    // Discard keeps working, and shows in the next tab.
    assert_eq!(e.apply(Input::Discard), vec![Effect::KeepDraft(None)]);
    assert!(!e.vm().unsaved);
    assert_eq!(e.apply(Input::Close), vec![Effect::CloseTab]);
}

#[test]
fn text_being_typed_outlives_the_page() {
    let mut e = open(record("r1", A()));
    e.typing(Some("{ \"half\": "));
    assert_eq!(e.vm().typed, None);
    assert_eq!(e.last_draft().typed.as_deref(), Some("{ \"half\": ")); // the flow itself is unchanged
    e.apply(Input::PageEnded { for_good: false });
    e.apply(Input::PageReady);
    assert_eq!(e.vm().typed.as_deref(), Some("{ \"half\": "));
    assert_eq!(e.apply(Input::DismissTyped), vec![Effect::KeepDraft(None)]);
    assert_eq!(e.vm().typed, None);
}

#[test]
fn an_ask_that_waited_when_the_page_ended_saves_nothing() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.apply(Input::Save);
    assert_eq!(e.apply(Input::PageEnded { for_good: false }), vec![]);
    assert_eq!(e.vm().problem.as_deref(), Some(texts::SILENT));
    assert_eq!(e.last_draft().flow, B());
    // A late answer to that ask saves nothing either.
    assert!(saves(&e.apply(Input::PageSaid(FlowPageMessage::Flow {
        round: 1,
        flow: B(),
        ask: Some(1),
        unapplied: false
    })))
    .is_empty());
}

#[test]
fn a_silent_page_saves_nothing_and_does_not_block_a_close() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.apply(Input::Save);
    let ask = e.ask.unwrap_or_else(|| panic!("an ask"));
    assert_eq!(e.apply(Input::PageSilent { ask }), vec![]);
    assert_eq!(e.vm().problem.as_deref(), Some(texts::SILENT));
    e.apply(Input::Close);
    let ask = e.ask.unwrap_or_else(|| panic!("an ask"));
    assert_eq!(e.apply(Input::PageSilent { ask }), vec![Effect::CloseTab]);
}

// ------------------------------------------------------------- opening

#[test]
fn nothing_opens_before_the_kept_files_are_loaded() {
    let mut e = Driver::new();
    e.apply(Input::PageReady);
    e.apply(Input::ReadAgain);
    assert_eq!(
        e.apply(Input::Read {
            read: 1,
            answer: Ok(record("r1", A()))
        }),
        vec![]
    );
    let out = e.apply(Input::Kept {
        draft: Some(draft(Some(("r1", A())), B())),
        layout: FlowLayout::new(),
    });
    // The draft, not the record; no KeepDraft.
    assert_eq!(out, vec![Effect::ToPage(open_event(1, B()))]);
}

#[test]
fn nothing_opens_before_the_page_is_ready() {
    let mut e = Driver::new();
    e.apply(Input::Kept {
        draft: None,
        layout: FlowLayout::new(),
    });
    e.apply(Input::ReadAgain);
    assert_eq!(
        e.apply(Input::Read {
            read: 1,
            answer: Ok(record("r1", A()))
        }),
        vec![]
    );
    assert_eq!(
        e.apply(Input::PageReady),
        vec![Effect::ToPage(open_event(1, A()))]
    );
}

#[test]
fn a_first_read_with_no_draft_opens_the_record() {
    let e = open(record("r1", A()));
    assert_eq!(e.flow, A());
    let vm = e.vm();
    assert!(!vm.unsaved && !vm.can_save && vm.can_edit);
    assert_eq!(vm.place, "main");
}

#[test]
fn a_draft_equal_to_the_record_is_dropped_but_for_its_typed_text() {
    let mut e = Driver::new();
    e.apply(Input::PageReady);
    e.apply(Input::Kept {
        draft: Some(draft(Some(("r1", A())), A())),
        layout: FlowLayout::new(),
    });
    let out = e.read_again(record("r1", A()));
    assert_eq!(
        out,
        vec![Effect::ToPage(open_event(1, A())), Effect::KeepDraft(None)]
    );

    let mut typed = draft(Some(("r1", A())), A());
    typed.typed = Some("half".into());
    let e = open_with(record("r1", A()), Some(typed));
    assert!(e.drafts.is_empty());
    assert_eq!(e.vm().typed.as_deref(), Some("half"));
}

#[test]
fn a_draft_on_a_moved_revision_with_the_same_flow_is_restored() {
    let mut e = open_with(record("r9", A()), Some(draft(Some(("r1", A())), B())));
    let banner = e.vm().banner.unwrap_or_else(|| panic!("a banner"));
    assert_eq!(banner.text, "Unsaved changes from Dec 21, 2026, 10:00 AM.");
    assert_eq!(
        banner.actions,
        vec![BannerAction::KeepEditing, BannerAction::Discard]
    );
    assert!(e.vm().can_save);
    assert_eq!(e.save().base_revision.as_deref(), Some("r9"));
}

#[test]
fn keep_editing_takes_the_banner_away() {
    let mut e = open_with(record("r1", A()), Some(draft(Some(("r1", A())), B())));
    assert_eq!(e.apply(Input::KeepEditing), vec![]);
    assert!(e.vm().banner.is_none() && e.vm().unsaved);
}

#[test]
fn a_draft_on_another_version_is_a_conflict() {
    let mut e = Driver::new();
    e.apply(Input::PageReady);
    e.apply(Input::Kept {
        draft: Some(draft(Some(("r1", A())), B())),
        layout: FlowLayout::new(),
    });
    let out = e.read_again(record("r2", C()));
    assert_eq!(
        out,
        vec![
            Effect::ToPage(open_event(1, B())),
            Effect::ToPage(FlowPageEvent::Compare {
                round: 1,
                mine: B(),
                saved: C()
            })
        ]
    );
    assert_eq!(
        e.vm().banner.map(|b| b.text),
        Some(texts::CONFLICT.to_owned())
    );
    assert!(!e.vm().can_save);
}

#[test]
fn a_draft_never_saved_opens_as_not_saved_yet() {
    let mut e = open_with_missing(Some(draft(None, B())));
    let vm = e.vm();
    assert_eq!(vm.place, texts::NOT_SAVED_YET);
    assert!(vm.can_save && vm.unsaved);
    let sent = e.save();
    assert_eq!(sent.base_revision, None);
    assert_eq!(sent.flow, B());
}

fn open_with_missing(kept: Option<Draft>) -> Driver {
    let mut d = Driver::new();
    d.apply(Input::PageReady);
    d.apply(Input::Kept {
        draft: kept,
        layout: FlowLayout::new(),
    });
    d.read_again_with(Err(refusal(
        FLOW_NOT_FOUND,
        "No flow review-and-ship is kept here.",
    )));
    d
}

#[test]
fn a_draft_of_a_deleted_flow_keeps_the_edits_or_goes() {
    let mut e = open_with_missing(Some(draft(Some(("r1", A())), B())));
    let banner = e.vm().banner.unwrap_or_else(|| panic!("a banner"));
    assert_eq!(banner.text, texts::DELETED_WITH_EDITS);
    assert_eq!(
        banner.actions,
        vec![BannerAction::KeepMine, BannerAction::DiscardAndClose]
    );
    assert!(!e.vm().can_save);
    // Keep mine: no base, so Save makes it again.
    assert_eq!(
        e.apply(Input::KeepMine),
        vec![Effect::KeepDraft(Some(draft(None, B())))]
    );
    assert_eq!(e.save().base_revision, None);

    let mut e = open_with_missing(Some(draft(Some(("r1", A())), B())));
    assert_eq!(
        e.apply(BannerAction::DiscardAndClose.input()),
        vec![Effect::KeepDraft(None), Effect::CloseTab]
    );
}

#[test]
fn a_deleted_flow_with_no_edits_offers_close() {
    let mut e = open_with_missing(None);
    let banner = e.vm().banner.unwrap_or_else(|| panic!("a banner"));
    assert_eq!(banner.text, texts::DELETED);
    assert_eq!(banner.actions, vec![BannerAction::Close]);
    // Close asks the page nothing, and empties the draft.
    assert_eq!(
        e.apply(BannerAction::Close.input()),
        vec![Effect::KeepDraft(None), Effect::CloseTab]
    );
}

#[test]
fn a_read_that_failed_with_nothing_shown_offers_try_again() {
    let mut e = Driver::new();
    e.apply(Input::PageReady);
    e.apply(Input::Kept {
        draft: None,
        layout: FlowLayout::new(),
    });
    assert_eq!(
        e.read_again_with(Err(Refusal {
            code: None,
            message: "no answer".into()
        })),
        vec![]
    );
    let banner = e.vm().banner.unwrap_or_else(|| panic!("a banner"));
    assert_eq!(banner.text, texts::READ_FAILED);
    assert_eq!(banner.actions, vec![BannerAction::TryAgain]);
    assert_eq!(
        e.apply(BannerAction::TryAgain.input()),
        vec![Effect::Read { read: 2 }]
    );
    assert_eq!(
        e.apply(Input::Read {
            read: 2,
            answer: Ok(record("r1", A()))
        }),
        vec![Effect::ToPage(open_event(1, A()))]
    );
    assert!(e.vm().banner.is_none());
}

#[test]
fn a_read_that_failed_with_the_flow_shown_changes_nothing() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    assert_eq!(
        e.read_again_with(Err(refusal("internal", "Something failed."))),
        vec![]
    );
    assert!(e.vm().banner.is_none() && e.vm().unsaved);
}

#[test]
fn an_older_read_s_answer_is_dropped() {
    let mut e = open(record("r1", A()));
    e.apply(Input::ReadAgain);
    e.apply(Input::ReadAgain);
    assert_eq!(
        e.apply(Input::Read {
            read: 2,
            answer: Ok(record("r2", C()))
        }),
        vec![]
    );
    assert_eq!(e.flow, A());
}

// ------------------------------------------------------- reading again

#[test]
fn a_read_of_the_same_flow_takes_its_place_and_reasons_quietly() {
    let mut e = open(record("r1", A()));
    let mut moved = record("r2", A());
    moved.place = FlowPlace::Branch;
    moved.not_run = vec![FlowNotRun {
        id: "agent-program-missing".into(),
        step: Some("start".into()),
        message: "Step start runs a program this runtime does not have.".into(),
    }];
    assert_eq!(e.read_again(moved), vec![]);
    let vm = e.vm();
    assert_eq!(vm.place, "flows/review-and-ship · Not merged");
    assert_eq!(
        vm.not_run,
        vec!["Step start runs a program this runtime does not have.".to_owned()]
    );
}

#[test]
fn a_read_of_another_flow_with_nothing_unsaved_opens_it() {
    let mut e = open(record("r1", A()));
    assert_eq!(
        e.read_again(record("r2", C())),
        vec![Effect::ToPage(open_event(2, C()))]
    );
    assert!(!e.vm().unsaved);
}

#[test]
fn a_read_equal_to_the_person_s_flow_leaves_nothing_unsaved() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    assert_eq!(
        e.read_again(record("r2", B())),
        vec![Effect::KeepDraft(None)]
    );
    assert!(!e.vm().unsaved);
}

#[test]
fn a_change_elsewhere_never_loses_edits() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    let out = e.read_again(record("r2", C()));
    assert_eq!(
        out,
        vec![
            Effect::ToPage(FlowPageEvent::Compare {
                round: 1,
                mine: B(),
                saved: C()
            }),
            Effect::KeepDraft(Some(draft(Some(("r1", A())), B())))
        ]
    );
    assert!(!e.vm().can_save);
    assert_eq!(e.last_draft().flow, B());
    e.apply(Input::KeepMine);
    assert_eq!(e.save().base_revision.as_deref(), Some("r2"));
}

#[test]
fn a_conflict_writes_the_person_s_edits_again() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    // Another process emptied the draft's file: nothing the editor hears.
    let out = e.read_again(record("r2", C()));
    assert!(out.contains(&Effect::KeepDraft(Some(draft(Some(("r1", A())), B())))));
}

#[test]
fn a_read_of_the_base_ends_a_standing_conflict() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.read_again(record("r2", C()));
    assert_eq!(
        e.read_again(record("r3", A())),
        vec![Effect::ToPage(FlowPageEvent::EndCompare { round: 1 })]
    );
    assert!(e.vm().banner.is_none() && e.vm().can_save);
}

#[test]
fn keep_mine_makes_the_saved_version_the_base() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.read_again(record("r2", C()));
    let out = e.apply(Input::KeepMine);
    assert_eq!(
        out,
        vec![
            Effect::ToPage(FlowPageEvent::EndCompare { round: 1 }),
            Effect::KeepDraft(Some(draft(Some(("r2", C())), B())))
        ]
    );
    let vm = e.vm();
    assert_eq!(vm.banner.map(|b| b.text), Some(texts::KEPT_MINE.to_owned()));
    assert!(vm.unsaved && vm.can_save);
}

#[test]
fn take_the_new_version_opens_it_and_forgets_typed_text() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.typing(Some("half"));
    e.read_again(record("r2", C()));
    let out = e.apply(Input::TakeSaved);
    assert_eq!(
        out,
        vec![Effect::ToPage(open_event(2, C())), Effect::KeepDraft(None)]
    );
    let vm = e.vm();
    assert!(!vm.unsaved && vm.banner.is_none() && vm.typed.is_none());
}

#[test]
fn discard_opens_the_saved_version() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    assert_eq!(
        e.apply(Input::Discard),
        vec![Effect::ToPage(open_event(2, A())), Effect::KeepDraft(None)]
    );
    assert!(!e.vm().unsaved);
}

#[test]
fn discard_of_a_flow_never_saved_closes_its_tab() {
    let mut e = open_with_missing(Some(draft(None, B())));
    assert_eq!(
        e.apply(Input::Discard),
        vec![Effect::KeepDraft(None), Effect::CloseTab]
    );
}

#[test]
fn a_deleted_flow_read_again_says_so() {
    let mut e = open(record("r1", A()));
    e.read_again_with(Err(refusal(FLOW_NOT_FOUND, "No flow is kept here.")));
    assert_eq!(
        e.vm().banner.map(|b| b.text),
        Some(texts::DELETED.to_owned())
    );
    assert_eq!(
        e.apply(Input::Close),
        vec![Effect::KeepDraft(None), Effect::CloseTab]
    );

    let mut e = open(record("r1", A()));
    e.edit(B());
    e.read_again_with(Err(refusal(FLOW_NOT_FOUND, "No flow is kept here.")));
    assert_eq!(
        e.vm().banner.map(|b| b.text),
        Some(texts::DELETED_WITH_EDITS.to_owned())
    );
}

// --------------------------------------------------------------- saving

#[test]
fn save_asks_the_page_then_sends_the_base_s_revision() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    let asked = e.apply(Input::Save);
    assert_eq!(
        asked,
        vec![
            Effect::ToPage(FlowPageEvent::Ask { round: 1, ask: 1 }),
            Effect::WaitFor { ask: 1 }
        ]
    );
    // The page applied the field being typed in: C.
    let out = e.answer_ask(C(), false);
    assert_eq!(
        out,
        vec![
            Effect::KeepDraft(Some(draft(Some(("r1", A())), C()))),
            Effect::Save(request(C(), "r1"))
        ]
    );
    assert!(e.vm().saving && !e.vm().can_save);
}

#[test]
fn too_large_says_so_and_saves_nothing() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.apply(Input::Save);
    let ask = e.ask;
    assert_eq!(
        e.apply(Input::PageSaid(FlowPageMessage::TooLarge { round: 1, ask })),
        vec![]
    );
    assert_eq!(e.vm().problem.as_deref(), Some(texts::TOO_LARGE));
    assert!(!e.vm().saving);
}

#[test]
fn saved_makes_the_record_the_base_and_keeps_edits_made_meanwhile() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.save();
    e.edit(C());
    let out = e.apply(Input::Saved(Ok(record("r2", B()))));
    assert_eq!(
        out,
        vec![Effect::KeepDraft(Some(draft(Some(("r2", B())), C())))]
    );
    assert!(e.vm().unsaved);
    // The page is not opened again, so its undo stays.
    assert!(!out.iter().any(|e| matches!(e, Effect::ToPage(_))));
}

#[test]
fn a_refused_save_of_an_unchanged_flow_is_sent_again_once() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.save();
    let out = e.apply(Input::Saved(Err(refusal(
        FLOW_CHANGED,
        "This flow changed since it was read.",
    ))));
    assert_eq!(out, vec![Effect::Read { read: 2 }]);
    let out = e.apply(Input::Read {
        read: 2,
        answer: Ok(record("r2", A())),
    });
    assert_eq!(out, vec![Effect::Save(request(B(), "r2"))]);
    let out = e.apply(Input::Saved(Err(refusal(
        FLOW_CHANGED,
        "This flow changed since it was read.",
    ))));
    assert_eq!(out, vec![]);
    assert_eq!(
        e.vm().problem.as_deref(),
        Some("This flow changed since it was read.")
    );
}

#[test]
fn a_refused_save_whose_read_shows_another_flow_is_a_conflict() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.save();
    e.apply(Input::Saved(Err(refusal(
        FLOW_CHANGED,
        "This flow changed since it was read.",
    ))));
    let out = e.apply(Input::Read {
        read: 2,
        answer: Ok(record("r2", C())),
    });
    assert!(saves(&out).is_empty());
    assert_eq!(
        e.vm().banner.map(|b| b.text),
        Some(texts::CONFLICT.to_owned())
    );
}

#[test]
fn replace_needed_asks_and_replace_sends_the_same_flow() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.save();
    e.apply(Input::Saved(Err(refusal(
        FLOW_REPLACE_NEEDED,
        "The saved version is not a valid flow.",
    ))));
    let banner = e.vm().banner.unwrap_or_else(|| panic!("a banner"));
    assert_eq!(
        banner.text,
        "The saved version is not a valid flow. What the file holds now will be lost."
    );
    assert_eq!(
        banner.actions,
        vec![BannerAction::Replace, BannerAction::Cancel]
    );
    assert_eq!(
        e.apply(BannerAction::Replace.input()),
        vec![Effect::Save(SaveFlowRequest {
            flow: B(),
            base_revision: Some("r1".into()),
            replace: true
        })]
    );
}

#[test]
fn cancel_takes_the_replace_banner_away() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.save();
    e.apply(Input::Saved(Err(refusal(
        FLOW_REPLACE_NEEDED,
        "Not valid.",
    ))));
    assert_eq!(e.apply(Input::CancelReplace), vec![]);
    assert!(e.vm().banner.is_none() && e.vm().can_save);
}

#[test]
fn another_refusal_shows_the_daemon_s_sentence_and_keeps_the_draft() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.save();
    let drafts = e.drafts.len();
    e.apply(Input::Saved(Err(refusal(
        "invalid_flow",
        "flows[0].edges[0]: an edge to nowhere.",
    ))));
    assert_eq!(
        e.vm().problem.as_deref(),
        Some("flows[0].edges[0]: an edge to nowhere.")
    );
    assert_eq!(e.drafts.len(), drafts);
    assert!(e.vm().can_save);
}

#[test]
fn a_save_with_no_answer_says_the_edits_are_kept() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.save();
    e.apply(Input::Saved(Err(Refusal {
        code: None,
        message: "the request timed out".into(),
    })));
    assert_eq!(e.vm().problem.as_deref(), Some(texts::NO_ANSWER));
}

#[test]
fn a_read_again_while_a_save_is_in_flight_waits_for_its_answer() {
    let mut e = open(record("r1", A()));
    e.apply(Input::ReadAgain); // read 2 runs
    e.edit(B());
    e.save(); // its answer is dropped by its number
    assert_eq!(e.apply(Input::ReadAgain), vec![]);
    assert_eq!(
        e.apply(Input::Read {
            read: 2,
            answer: Ok(record("r1", A()))
        }),
        vec![]
    );
    let out = e.apply(Input::Saved(Ok(record("r2", B()))));
    assert_eq!(out, vec![Effect::KeepDraft(None), Effect::Read { read: 3 }]);
}

#[test]
fn a_flow_the_page_cannot_show_is_never_saved() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    assert_eq!(
        e.apply(Input::PageSaid(FlowPageMessage::CannotShow {
            round: 1,
            ask: None
        })),
        vec![]
    );
    let vm = e.vm();
    assert!(!vm.can_save && !vm.can_edit);
    assert_eq!(vm.problem.as_deref(), Some(texts::CANNOT_SHOW));
    assert_eq!(e.apply(Input::Save), vec![]);
}

#[test]
fn cannot_show_names_the_record_s_problem_and_answers_an_ask_at_once() {
    let mut broken = record("r1", json!({ "id": ID }));
    broken.problem = Some(FlowProblem {
        path: "flows[0]".into(),
        message: "flows[0]: nodes is missing.".into(),
    });
    let mut e = open(broken);
    e.apply(Input::Copy);
    let ask = e.ask;
    let out = e.apply(Input::PageSaid(FlowPageMessage::CannotShow {
        round: 1,
        ask,
    }));
    assert!(matches!(out.as_slice(), [Effect::HandOver { .. }]));
    assert_eq!(
        e.vm().problem.as_deref(),
        Some("This flow's file cannot be drawn. flows[0]: nodes is missing.")
    );
}

#[test]
fn a_read_only_flow_is_opened_read_only_and_its_messages_are_ignored() {
    let mut newer = record("r1", A());
    newer.read_only = true;
    newer.problem = Some(FlowProblem {
        path: "flows[0]".into(),
        message: "This flow was made by a newer Helmsmith.".into(),
    });
    let mut d = Driver::new();
    d.apply(Input::PageReady);
    d.apply(Input::Kept {
        draft: None,
        layout: FlowLayout::new(),
    });
    let out = d.read_again(newer);
    assert_eq!(
        out,
        vec![Effect::ToPage(FlowPageEvent::Open {
            round: 1,
            flow: A(),
            layout: FlowLayout::new(),
            read_only: true
        })]
    );
    assert_eq!(d.edit(B()), vec![]);
    assert_eq!(d.apply(Input::SetDescription("new".into())), vec![]);
    let vm = d.vm();
    assert!(!vm.can_save && !vm.can_edit && !vm.unsaved);
    assert_eq!(
        vm.problem.as_deref(),
        Some("This flow was made by a newer Helmsmith.")
    );
}

#[test]
fn the_description_is_the_header_s_own() {
    let mut first = A();
    first["description"] = json!("old");
    let mut e = open(record("r1", first.clone()));
    let out = e.apply(Input::SetDescription("new".into()));
    let mut described = first.clone();
    described["description"] = json!("new");
    assert_eq!(
        out,
        vec![Effect::KeepDraft(Some(draft(
            Some(("r1", first.clone())),
            described.clone()
        )))]
    );
    assert_eq!(e.vm().description, "new");
    // The page sends a flow with the old description: the header's wins.
    let mut edited = B();
    edited["description"] = json!("old");
    e.edit(edited);
    let sent = e.save();
    assert_eq!(sent.flow["description"], json!("new"));
    assert_eq!(sent.flow["nodes"], B()["nodes"]);
    // An empty description removes the field.
    let mut e = open(record("r1", first));
    e.apply(Input::SetDescription(String::new()));
    // The page answers with the old description: the header's emptied
    // field wins.
    assert!(e.save().flow.get("description").is_none());
}

#[test]
fn keep_editing_and_cancel_change_nothing_else() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    assert_eq!(e.apply(Input::KeepEditing), vec![]);
    assert_eq!(e.apply(Input::CancelReplace), vec![]);
    assert!(e.vm().unsaved && e.vm().can_save);
}

// --------------------------------------------------------- close, copy

#[test]
fn close_asks_the_page_and_its_answer_keeps_the_draft_then_closes() {
    let mut e = open(record("r1", A()));
    let asked = e.apply(Input::Close);
    assert_eq!(
        asked,
        vec![
            Effect::ToPage(FlowPageEvent::Ask { round: 1, ask: 1 }),
            Effect::WaitFor { ask: 1 }
        ]
    );
    let out = e.answer_ask(B(), false);
    assert_eq!(
        out,
        vec![
            Effect::KeepDraft(Some(draft(Some(("r1", A())), B()))),
            Effect::CloseTab
        ]
    );
}

#[test]
fn a_second_close_while_the_page_is_asked_closes_at_once() {
    let mut e = open(record("r1", A()));
    e.apply(Input::Close);
    assert_eq!(e.apply(Input::Close), vec![Effect::CloseTab]);
}

#[test]
fn copy_hands_over_the_flow_as_the_person_has_it() {
    let mut e = open(record("r1", A()));
    e.apply(Input::Copy);
    let out = e.answer_ask(B(), false);
    assert_eq!(
        out.last(),
        Some(&Effect::HandOver {
            flow: B(),
            layout: FlowLayout::new()
        })
    );
    e.apply(Input::Copy);
    assert!(!e
        .answer_ask(C(), true)
        .iter()
        .any(|e| matches!(e, Effect::HandOver { .. })));
    assert_eq!(e.vm().problem.as_deref(), Some(texts::UNAPPLIED));
}

#[test]
fn debug_prints_no_flow() {
    let mut secret = A();
    secret["description"] = json!("sekrit-words");
    let mut e = open(record("r1", secret));
    e.typing(Some("sekrit-words"));
    let printed = format!("{:?}", e.editor);
    assert!(
        !printed.contains("sekrit-words") && !printed.contains(ID),
        "{printed}"
    );
    let out = e.apply(Input::Copy);
    let printed = format!("{out:?} {:?}", Input::SetDescription("sekrit-words".into()));
    assert!(!printed.contains("sekrit-words"), "{printed}");
}

#[test]
fn save_asks_the_page_when_the_only_edit_is_being_typed() {
    let mut e = open(record("r1", A()));
    e.typing(Some("{ \"build\": "));
    assert!(e.vm().can_save, "typed text can be saved");
    let asked = e.apply(Input::Save);
    assert!(matches!(
        asked.as_slice(),
        [
            Effect::ToPage(FlowPageEvent::Ask { .. }),
            Effect::WaitFor { .. }
        ]
    ));
    // The page applies the field: the flow is B.
    assert_eq!(saves(&e.answer_ask(B(), false)), vec![request(B(), "r1")]);
}

#[test]
fn save_asks_the_page_even_before_it_said_anything_is_typed() {
    let mut e = open(record("r1", A()));
    assert!(!e.vm().can_save);
    // Within the first 250 ms of typing, the app has heard nothing yet.
    let asked = e.apply(Input::Save);
    assert!(matches!(
        asked.first(),
        Some(Effect::ToPage(FlowPageEvent::Ask { .. }))
    ));
    assert_eq!(saves(&e.answer_ask(B(), false)), vec![request(B(), "r1")]);
    // With nothing typed, the answer sends nothing.
    let mut e = open(record("r1", A()));
    e.apply(Input::Save);
    assert_eq!(e.answer_ask(A(), false), vec![]);
    assert!(!e.vm().saving);
}

#[test]
fn text_typed_in_a_round_that_was_replaced_is_offered_to_copy() {
    let mut e = open(record("r1", A()));
    e.typing(Some("half"));
    // The flow changed elsewhere with nothing unsaved: it opens anew, and
    // the field the text was in is gone.
    e.read_again(record("r2", C()));
    assert_eq!(e.vm().typed.as_deref(), Some("half"));
    assert_eq!(e.apply(Input::DismissTyped), vec![Effect::KeepDraft(None)]);
}

#[test]
fn a_flow_that_comes_back_after_it_was_deleted_drops_the_banner() {
    let mut e = open(record("r1", A()));
    e.read_again_with(Err(refusal(FLOW_NOT_FOUND, "No flow is kept here.")));
    assert!(e.vm().banner.is_some());
    e.read_again(record("r2", A()));
    assert!(e.vm().banner.is_none());
}

#[test]
fn typed_text_on_a_flow_that_moved_is_kept_on_the_new_base() {
    let mut e = open(record("r1", A()));
    e.typing(Some("half"));
    let out = e.read_again(record("r2", C()));
    let mut moved = draft(Some(("r2", C())), C());
    moved.typed = Some("half".into());
    assert_eq!(
        out,
        vec![
            Effect::ToPage(open_event(2, C())),
            Effect::KeepDraft(Some(moved))
        ]
    );
    // After a restart, the kept draft is no conflict.
    let again = open_with(record("r2", C()), Some(e.last_draft()));
    let vm = again.vm();
    assert!(vm.banner.is_none() && !vm.unsaved);
    assert_eq!(vm.typed.as_deref(), Some("half"));
}

// ------------------------------------------------ leaving the view, and closes

fn is_ask(out: &[Effect]) -> bool {
    matches!(
        out,
        [
            Effect::ToPage(FlowPageEvent::Ask { .. }),
            Effect::WaitFor { .. }
        ]
    )
}

#[test]
fn leaving_takes_the_field_being_typed_in_and_refuses_nothing() {
    let mut e = open(record("r1", A()));
    let asked = e.apply(Input::Rest);
    assert!(is_ask(&asked), "{asked:?}");
    // The page applies the field: its flow is an edit, and text not valid says nothing.
    let out = e.answer_ask(B(), true);
    assert_eq!(out.len(), 1, "{out:?}");
    assert_eq!(e.last_draft().flow, B());
    assert_eq!(e.vm().problem, None, "no sentence");
    let close = e.apply(Input::Close);
    assert!(is_ask(&close), "the next Close is not affected: {close:?}");

    // Silence says nothing.
    let mut s = open(record("r1", A()));
    s.apply(Input::Rest);
    let ask = s.ask.unwrap_or_else(|| panic!("an ask"));
    assert_eq!(s.apply(Input::PageSilent { ask }), vec![]);
    assert_eq!(s.vm().problem, None);

    // With no page listening, nothing is asked.
    let mut g = open(record("r1", A()));
    g.apply(Input::PageEnded { for_good: false });
    assert_eq!(g.apply(Input::Rest), vec![]);
}

#[test]
fn a_rest_never_replaces_a_waiting_save() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    assert!(is_ask(&e.apply(Input::Save)));
    assert_eq!(e.apply(Input::Rest), vec![], "the save's ask waits on");
    let out = e.answer_ask(B(), false);
    assert_eq!(saves(&out), [request(B(), "r1")]);
}

#[test]
fn a_save_right_after_coming_back_is_not_lost() {
    let mut e = open(record("r1", A()));
    assert!(is_ask(&e.apply(Input::Rest)));
    let rest = e.ask.unwrap_or_else(|| panic!("an ask"));
    // Back in the view, Save at once: it asks in the Rest's place.
    let asked = e.apply(Input::Save);
    assert!(is_ask(&asked), "{asked:?}");
    let save = e.ask.unwrap_or_else(|| panic!("an ask"));
    assert_ne!(rest, save);
    // The Rest's late answer is still an edit.
    let round = e.round();
    let late = e.apply(Input::PageSaid(FlowPageMessage::Flow {
        round,
        flow: B(),
        ask: Some(rest),
        unapplied: false,
    }));
    assert!(saves(&late).is_empty(), "{late:?}");
    assert_eq!(e.last_draft().flow, B());
    let out = e.answer_ask(B(), false);
    assert_eq!(saves(&out), [request(B(), "r1")]);
}

#[test]
fn a_close_waits_for_the_save_that_runs() {
    // A save in flight.
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.save();
    assert_eq!(e.apply(Input::Close), vec![], "it waits");
    let out = e.apply(Input::Saved(Ok(record("r2", B()))));
    assert_eq!(out.last(), Some(&Effect::CloseTab), "{out:?}");

    // A save's ask waiting.
    let mut f = open(record("r1", A()));
    f.edit(B());
    assert!(is_ask(&f.apply(Input::Save)));
    assert_eq!(f.apply(Input::Close), vec![]);
    let sent = f.answer_ask(B(), false);
    assert_eq!(saves(&sent), [request(B(), "r1")]);
    assert!(!sent.contains(&Effect::CloseTab));
    let out = f.apply(Input::Saved(Ok(record("r2", B()))));
    assert_eq!(out.last(), Some(&Effect::CloseTab));

    // A second Close goes at once.
    let mut g = open(record("r1", A()));
    g.edit(B());
    g.save();
    assert_eq!(g.apply(Input::Close), vec![]);
    assert_eq!(g.apply(Input::Close), vec![Effect::CloseTab]);
}

#[test]
fn a_refused_save_drops_the_waiting_close() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.save();
    e.apply(Input::Close);
    let out = e.apply(Input::Saved(Err(refusal(
        "invalid_flow",
        "The flow is not valid.",
    ))));
    assert!(!out.contains(&Effect::CloseTab), "{out:?}");
    assert_eq!(e.vm().problem.as_deref(), Some("The flow is not valid."));
    assert!(is_ask(&e.apply(Input::Close)), "the next Close asks anew");

    // A flow_changed that is sent once more keeps the Close waiting.
    let mut f = open(record("r1", A()));
    f.edit(B());
    f.save();
    f.apply(Input::Close);
    let out = f.apply(Input::Saved(Err(refusal(FLOW_CHANGED, "It moved."))));
    assert_eq!(out, vec![Effect::Read { read: 2 }]);
    let read = f.apply(Input::Read {
        read: 2,
        answer: Ok(record("r2", A())),
    });
    assert_eq!(saves(&read), [request(B(), "r2")]);
    let out = f.apply(Input::Saved(Ok(record("r3", B()))));
    assert_eq!(out.last(), Some(&Effect::CloseTab));
}

#[test]
fn a_page_that_ended_for_good_offers_to_open_again() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.apply(Input::PageEnded { for_good: true });
    let banner = e.vm().banner.unwrap_or_else(|| panic!("a banner"));
    assert_eq!(banner.text, texts::STOPPED);
    assert_eq!(
        texts::STOPPED,
        "This flow's editor stopped. Open it again to go on."
    );
    assert_eq!(banner.actions, vec![BannerAction::OpenAgain]);
    assert_eq!(BannerAction::OpenAgain.input(), Input::Close);
    assert_eq!(
        e.apply(Input::Close),
        vec![Effect::CloseTab],
        "asks nothing"
    );
    assert_eq!(e.last_draft().flow, B(), "the edits stay in the draft");
}

#[test]
fn too_large_answering_a_save_drops_the_waiting_close() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    assert!(is_ask(&e.apply(Input::Save)));
    let ask = e.ask.unwrap_or_else(|| panic!("an ask"));
    assert_eq!(
        e.apply(Input::Close),
        vec![],
        "the close waits for the save"
    );
    let round = e.round();
    e.apply(Input::PageSaid(FlowPageMessage::TooLarge {
        round,
        ask: Some(ask),
    }));
    assert_eq!(e.vm().problem.as_deref(), Some(texts::TOO_LARGE));
    assert!(!e.editor.closing(), "the save ended: the close is dropped");
    e.edit(C());
    let sent = e.save();
    assert_eq!(sent, request(C(), "r1"));
    let out = e.apply(Input::Saved(Ok(record("r2", C()))));
    assert!(
        !out.contains(&Effect::CloseTab),
        "no close comes later: {out:?}"
    );
}

#[test]
fn a_resave_whose_read_fails_says_so() {
    let mut e = open(record("r1", A()));
    e.edit(B());
    e.save();
    let out = e.apply(Input::Saved(Err(refusal(FLOW_CHANGED, "It moved."))));
    assert_eq!(out, vec![Effect::Read { read: 2 }]);
    e.apply(Input::Read {
        read: 2,
        answer: Err(Refusal {
            code: None,
            message: "the connection could not be made".into(),
        }),
    });
    assert_eq!(e.vm().problem.as_deref(), Some(texts::NO_ANSWER));
    let mut f = open(record("r1", A()));
    f.edit(B());
    f.save();
    f.apply(Input::Saved(Err(refusal(FLOW_CHANGED, "It moved."))));
    f.apply(Input::Read {
        read: 2,
        answer: Err(refusal("flows_unavailable", "Flows cannot be read now.")),
    });
    assert_eq!(f.vm().problem.as_deref(), Some("Flows cannot be read now."));
}

#[test]
fn debug_forms_of_every_input_and_effect_print_no_flow() {
    let mut secret = A();
    secret["description"] = json!("sekrit-words");
    let draft = draft(Some(("r1", secret.clone())), secret.clone());
    let printed = format!(
        "{:?} {:?} {:?} {:?} {:?} {:?} {:?}",
        Effect::Save(request(secret.clone(), "r1")),
        Effect::KeepDraft(Some(draft.clone())),
        Effect::HandOver {
            flow: secret.clone(),
            layout: FlowLayout::new()
        },
        Input::PageSaid(flow_message(1, secret.clone())),
        Input::Read {
            read: 1,
            answer: Ok(record("r1", secret.clone()))
        },
        Input::Kept {
            draft: Some(draft),
            layout: FlowLayout::new()
        },
        Input::Saved(Err(refusal("invalid_flow", "sekrit-words are not allowed"))),
    );
    assert!(
        !printed.contains("sekrit-words") && !printed.contains(ID),
        "{printed}"
    );
}
