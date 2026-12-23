//! The Flows view's cards and its page's bar: a card per flow opens it, the frame's switcher and
//! ⌘[ ⌘] move between flows, and New flow, Duplicate, Delete and Fetch. Headless
//! (`#[gpui_kit::test]`), with the flows' commands and the pages faked.

mod common;

use common::flow_view::*;
use common::flows::{list, summary, FlowCall, FlowReply};
use common::steps::{click, drawn, frame, type_into, with_window};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, TestAppContext};
use helmsmith_center_host::{PageMessage, PageNews};
use helmsmith_desktop_app::app::flows_keep::Draft;
use helmsmith_desktop_app::app::views::full_view_frame::ids::{
    add_card_id, crumb_id, explainer_id, switcher_backdrop_id, switcher_id, switcher_item_id,
    switcher_list_id, try_again_id,
};
use helmsmith_flows_desktop::views::flow_files::FLOW_IMPORT_ID;
use helmsmith_flows_desktop::views::flow_panel::{FLOW_DESCRIPTION_ID, FLOW_VIEW_ID};
use helmsmith_flows_desktop::views::flow_picker::{
    delete_question, start_choice_id, FLOW_DELETE_ID, FLOW_DUPLICATE_ID, FLOW_FETCH_ID,
    FLOW_MORE_ID, FLOW_NEW_ID, FLOW_NOTICE_ID, FLOW_SHEET_INPUT_ID, FLOW_SHEET_OK_ID,
    FLOW_SHEET_SENTENCE_ID,
};
use helmsmith_flows_model::card_vm::FLOWS_EXPLAINER;
use helmsmith_flows_model::new_flow::{copy_of, new_flow, Start};
use helmsmith_protocol::flow_page::FlowPageMessage;
use serde_json::Value;

fn named(cx: &mut TestAppContext, view: &View, id: impl Into<ElementId>) -> Option<String> {
    let id = id.into();
    with_window(cx, view.window(), |window, _| {
        window
            .try_find(id)
            .and_then(|e| e.label().map(str::to_owned))
    })
}

fn not_found() -> FlowReply {
    FlowReply::refused(404, "flow_not_found", "No flow of that id is kept here.")
}

/// The page of the flow shown answers its last ask with `flow`.
fn answer_last(cx: &mut TestAppContext, view: &View, flow: Value) {
    let (id, kind) = view.page();
    let ask = view
        .last_ask(id)
        .unwrap_or_else(|| panic!("the page was asked"));
    let round = view.last_open().0;
    view.answer(cx, &kind, round, ask, flow, false);
}

fn focused(cx: &mut TestAppContext, view: &View, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, view.window(), |window, _| {
        window.try_find(id).and_then(|e| e.focused()) == Some(true)
    })
}

/// Whether the switcher's search has the keyboard.
fn search_focused(cx: &mut TestAppContext, view: &View) -> bool {
    let frame_entity = view
        .shell
        .shell
        .read_with(cx, |shell, _| shell.full_view_frame(FLOWS))
        .unwrap_or_else(|| panic!("the Flows view has its frame"));
    with_window(cx, view.window(), |window, cx| {
        frame_entity.read(cx).search_focus(cx).is_focused(window)
    })
}

/// Gives the header's switcher button the keyboard.
fn focus_switcher(cx: &mut TestAppContext, view: &View) {
    let frame_entity = view
        .shell
        .shell
        .read_with(cx, |shell, _| shell.full_view_frame(FLOWS))
        .unwrap_or_else(|| panic!("the Flows view has its frame"));
    with_window(cx, view.window(), |window, cx| {
        frame_entity.read(cx).switcher_focus().focus(window, cx);
    });
    frame(cx, view.window());
}

#[gpui_kit::test]
fn a_card_shows_its_flow(cx: &mut TestAppContext) {
    let view = on_two(cx);
    assert_eq!(
        view.title(cx).as_deref(),
        Some("Flow: implement-and-review")
    );
    click(cx, view.window(), crumb_id(FLOWS));
    assert!(!view.on_page(cx), "the crumb goes back to the cards");
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.open_card(cx, RS);
    answer_last(cx, &view, version(IR, &["start"]));
    view.ready(cx);
    assert!(view.on_page(cx));
    assert_eq!(view.last_open(), (1, A()));
    assert_eq!(view.title(cx).as_deref(), Some("Flow: review-and-ship"));

    click(cx, view.window(), switcher_id(FLOWS));
    view.fake
        .queue(FlowReply::Record(record(version(IR, &["start"]), "r1")));
    click(cx, view.window(), switcher_item_id(FLOWS, IR));
    answer_last(cx, &view, A());
    view.ready(cx);
    assert!(!drawn(cx, view.window(), switcher_list_id(FLOWS)));
    assert_eq!(
        view.title(cx).as_deref(),
        Some("Flow: implement-and-review")
    );
}

#[gpui_kit::test]
fn a_card_says_where_and_whether_it_runs(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |_| {});
    let mut cannot = summary(RS, "r1");
    cannot.not_run = 2;
    view.fake
        .queue_list(FlowReply::List(list(vec![summary(IR, "r1"), cannot])));
    click(cx, view.window(), flows_button());
    assert_eq!(
        named(cx, &view, card(RS)).as_deref(),
        Some("review-and-ship, Cannot run here (2)")
    );
    assert_eq!(
        named(cx, &view, card(IR)).as_deref(),
        Some("implement-and-review, Runs here")
    );
    assert!(view.texts_of(cx, card(RS)).contains(&"main".to_owned()));
    assert!(view
        .texts_of(cx, card(IR))
        .contains(&"1 step: start".to_owned()));
}

#[gpui_kit::test]
fn the_switcher_works_from_the_keyboard_and_gives_the_keyboard_back(cx: &mut TestAppContext) {
    let view = on_two(cx);
    focus_switcher(cx, &view);
    view.press(cx, "enter");
    assert!(
        drawn(cx, view.window(), switcher_list_id(FLOWS)),
        "Enter opens it"
    );
    assert!(search_focused(cx, &view), "the search has the keyboard");
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.press(cx, "down");
    view.press(cx, "enter");
    assert!(!drawn(cx, view.window(), switcher_list_id(FLOWS)));
    answer_last(cx, &view, version(IR, &["start"]));
    view.ready(cx);
    assert_eq!(
        view.last_open(),
        (1, A()),
        "Down and Enter chose the second"
    );
    focus_switcher(cx, &view);
    view.press(cx, "space");
    assert!(
        drawn(cx, view.window(), switcher_list_id(FLOWS)),
        "Space opens it"
    );
    view.press(cx, "escape");
    assert!(
        !drawn(cx, view.window(), switcher_list_id(FLOWS)),
        "Esc closes it"
    );
    assert!(
        focused(cx, &view, switcher_id(FLOWS)),
        "the keyboard is back on the button"
    );
}

#[gpui_kit::test]
fn before_the_first_answer_the_drafts_are_listed(cx: &mut TestAppContext) {
    let view = View::open(cx, false, |folder| {
        let draft = Draft::new(None, A(), chrono::Utc::now());
        files(folder).write_draft(RS, Some(&draft));
    });
    click(cx, view.window(), flows_button());
    assert_eq!(
        named(cx, &view, card(RS)).as_deref(),
        Some("review-and-ship")
    );
    assert!(view
        .texts_of(cx, card(RS))
        .contains(&"Unsaved changes".to_owned()));
    assert!(drawn(cx, view.window(), try_again_id(FLOWS)));
    view.open_card(cx, RS);
    view.ready(cx);
    assert!(
        view.texts_in(cx, "flow-banner")
            .contains(&helmsmith_flows_model::editor::texts::READ_FAILED.to_owned()),
        "offline, the one chosen cannot be read"
    );
}

#[gpui_kit::test]
fn a_draft_marks_the_button_while_the_view_is_closed(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |folder| {
        let draft = Draft::new(None, A(), chrono::Utc::now());
        files(folder).write_draft(RS, Some(&draft));
    });
    frame(cx, view.window());
    assert_eq!(
        named(cx, &view, flows_button()).as_deref(),
        Some("Flows, unsaved changes")
    );
    let clean = View::open(cx, true, |_| {});
    assert_eq!(named(cx, &clean, flows_button()).as_deref(), Some("Flows"));
}

/// New flow `id` from `start`, chosen in New flow's dialog.
fn make_new(cx: &mut TestAppContext, view: &View, id: &str, start: Option<Start>) {
    if let Some(start) = start {
        click(cx, view.window(), start_choice_id(start));
    }
    type_into(cx, view.window(), FLOW_SHEET_INPUT_ID, id);
    click(cx, view.window(), FLOW_SHEET_OK_ID);
}

#[gpui_kit::test]
fn new_flow_opens_an_unsaved_draft_and_saves_with_no_revision(cx: &mut TestAppContext) {
    let view = on_a(cx);
    click(cx, view.window(), FLOW_NEW_ID);
    view.fake.queue(not_found());
    make_new(cx, &view, "fresh", None);
    let kept = view.draft(cx, "fresh").map(|d| (d.base.is_none(), d.flow));
    assert_eq!(kept, Some((true, new_flow("fresh", Start::Empty))));
    answer_last(cx, &view, A());
    view.ready(cx);
    assert_eq!(view.last_open(), (1, new_flow("fresh", Start::Empty)));
    view.fake.queue(FlowReply::Record(record(
        new_flow("fresh", Start::Empty),
        "r1",
    )));
    save_with(cx, &view, new_flow("fresh", Start::Empty));
    let saves = view.saves();
    assert_eq!(
        saves
            .last()
            .map(|(id, r)| (id.as_str(), r.base_revision.clone())),
        Some(("fresh", None))
    );
}

#[gpui_kit::test]
fn a_taken_id_is_refused_in_the_dialog(cx: &mut TestAppContext) {
    let view = on_a(cx);
    click(cx, view.window(), FLOW_NEW_ID);
    make_new(cx, &view, RS, None);
    assert_eq!(
        view.texts_in(cx, FLOW_SHEET_SENTENCE_ID),
        ["A flow named review-and-ship is already here."]
    );
}

#[gpui_kit::test]
fn duplicate_takes_what_is_on_screen(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_DUPLICATE_ID);
    click(cx, view.window(), FLOW_SHEET_OK_ID);
    answer_last(cx, &view, B());
    let copy = format!("{RS}-copy");
    let kept = view.draft(cx, &copy).map(|d| d.flow);
    assert_eq!(
        kept,
        Some(copy_of(&copy, &B())),
        "what was on screen, with the new id"
    );
}

#[gpui_kit::test]
fn delete_asks_first_and_returns_to_the_cards(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let (first, _) = view.page();
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_DELETE_ID);
    assert_eq!(
        view.texts_in(cx, FLOW_SHEET_SENTENCE_ID),
        [delete_question(IR, false)]
    );
    assert!(
        view.fake
            .calls()
            .iter()
            .all(|c| !matches!(c, FlowCall::Delete(..))),
        "asked first"
    );
    view.fake.queue(FlowReply::Deleted);
    click(cx, view.window(), FLOW_SHEET_OK_ID);
    assert!(view
        .fake
        .calls()
        .contains(&FlowCall::Delete(IR.into(), Some("r1".into()))));
    assert!(view.closed_page(first), "its page is closed");
    assert!(!view.on_page(cx), "the view is back on its cards");
    assert_eq!(view.reads_of(RS), 0, "no other flow is shown by itself");
    assert_eq!(view.pages_opened().len(), 1);
}

#[gpui_kit::test]
fn a_refused_delete_keeps_the_flow_and_its_edits(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_DELETE_ID);
    let sentence = "The flow changed since it was read.";
    view.fake
        .queue(FlowReply::refused(409, "flow_changed", sentence));
    click(cx, view.window(), FLOW_SHEET_OK_ID);
    assert_eq!(view.texts_in(cx, FLOW_NOTICE_ID), [sentence]);
    assert_eq!(view.draft(cx, RS).map(|d| d.flow), Some(B()));
    let (id, _) = view.page();
    assert!(!view.closed_page(id));
}

#[gpui_kit::test]
fn a_deleted_flow_s_draft_does_not_come_back(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let (_, kind) = view.page();
    view.edit(cx, 1, version(IR, &["start", "build"]));
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_DELETE_ID);
    view.fake.queue(FlowReply::Deleted);
    click(cx, view.window(), FLOW_SHEET_OK_ID);
    assert!(view.draft(cx, IR).is_none());
    view.say_on(
        cx,
        &kind,
        PageNews::Said(PageMessage::Flow(FlowPageMessage::Flow {
            round: 1,
            flow: version(IR, &["late"]),
            ask: None,
            unapplied: false,
        })),
    );
    assert!(
        view.draft(cx, IR).is_none(),
        "a late message brings nothing back"
    );
}

#[gpui_kit::test]
fn fetch_shows_its_refusal(cx: &mut TestAppContext) {
    let view = on_a(cx);
    click(cx, view.window(), FLOW_MORE_ID);
    let sentence = "This runtime's META has no remote to fetch from.";
    view.fake
        .queue(FlowReply::refused(409, "no_remote", sentence));
    click(cx, view.window(), FLOW_FETCH_ID);
    assert!(view.fake.calls().contains(&FlowCall::Fetch));
    assert_eq!(view.texts_in(cx, FLOW_NOTICE_ID), [sentence]);
}

#[gpui_kit::test]
fn new_flow_waits_for_the_kept_files(cx: &mut TestAppContext) {
    let view = View::open(cx, false, |_| {});
    click(cx, view.window(), flows_button());
    click(cx, view.window(), add_card_id(FLOWS));
    assert!(
        !drawn(cx, view.window(), FLOW_SHEET_INPUT_ID),
        "no dialog before the list"
    );
}

#[gpui_kit::test]
fn a_failed_read_can_be_tried_again(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |_| {});
    let refused = || FlowReply::refused(503, "flows_unavailable", "Not now.");
    view.fake.queue_list(refused());
    click(cx, view.window(), flows_button());
    // The window becoming active with the first press may read once more: refused too.
    while view.fake.waiting() > 0 {
        view.fake.answer(refused());
        frame(cx, view.window());
    }
    let lists = |view: &View| {
        view.fake
            .calls()
            .iter()
            .filter(|c| **c == FlowCall::List)
            .count()
    };
    let before = lists(&view);
    view.fake.queue_list(FlowReply::List(list(Vec::new())));
    click(cx, view.window(), try_again_id(FLOWS));
    assert_eq!(
        lists(&view),
        before + 1,
        "Try again reads the list once more"
    );
    assert_eq!(view.texts_of(cx, explainer_id(FLOWS)), [FLOWS_EXPLAINER]);
}

#[gpui_kit::test]
fn flows_of_another_runtime_are_not_shown(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |folder| {
        let other = helmsmith_desktop_app::app::workspaces::RuntimeId::parse(
            "0d3f8a52-9a4e-4f1b-8c2d-5e6f7a8b9c0e",
        )
        .unwrap_or_else(|| panic!("a runtime id"));
        let draft = Draft::new(None, A(), chrono::Utc::now());
        helmsmith_desktop_app::app::flows_keep::FlowFiles::new(folder, &other)
            .write_draft(RS, Some(&draft));
    });
    view.fake.queue_list(FlowReply::List(list(Vec::new())));
    click(cx, view.window(), flows_button());
    assert!(!drawn(cx, view.window(), card(RS)));
}

#[gpui_kit::test]
fn with_no_flows_the_add_card_and_the_explainer_show_and_new_flow_offers_the_starts(
    cx: &mut TestAppContext,
) {
    let view = View::open(cx, true, |_| {});
    view.fake.queue_list(FlowReply::List(list(Vec::new())));
    click(cx, view.window(), flows_button());
    assert_eq!(view.texts_of(cx, explainer_id(FLOWS)), [FLOWS_EXPLAINER]);
    click(cx, view.window(), add_card_id(FLOWS));
    for start in Start::ALL {
        assert!(drawn(cx, view.window(), start_choice_id(start)));
    }
    view.fake.queue(not_found());
    make_new(cx, &view, "made", Some(Start::ImplementAndReview));
    assert!(view.on_page(cx), "the new draft's page shows");
    assert!(
        focused(cx, &view, FLOW_VIEW_ID),
        "the page has the keyboard"
    );
    view.ready(cx);
    assert_eq!(
        view.last_open(),
        (1, new_flow("made", Start::ImplementAndReview)),
        "the start chosen"
    );
}

#[gpui_kit::test]
fn with_no_flows_import_and_fetch_are_offered_on_the_cards(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |_| {});
    view.fake.queue_list(FlowReply::List(list(Vec::new())));
    click(cx, view.window(), flows_button());
    assert!(drawn(cx, view.window(), FLOW_IMPORT_ID));
    let sentence = "This runtime's META has no remote to fetch from.";
    view.fake
        .queue(FlowReply::refused(409, "no_remote", sentence));
    click(cx, view.window(), FLOW_FETCH_ID);
    assert!(view.fake.calls().contains(&FlowCall::Fetch));
    assert!(
        view.texts_in(cx, FLOW_NOTICE_ID)
            .contains(&sentence.to_owned()),
        "the notice shows over the cards"
    );
}

#[gpui_kit::test]
fn a_second_act_never_drops_the_first(cx: &mut TestAppContext) {
    let view = on_a(cx);
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_FETCH_ID);
    assert_eq!(view.fake.waiting(), 1, "the fetch waits");
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_DELETE_ID);
    view.fake
        .queue(FlowReply::refused(409, "flow_changed", "It moved."));
    click(cx, view.window(), FLOW_SHEET_OK_ID);
    let sentence = "This runtime's META has no remote to fetch from.";
    view.fake
        .answer(FlowReply::refused(409, "no_remote", sentence));
    frame(cx, view.window());
    assert_eq!(
        view.texts_in(cx, FLOW_NOTICE_ID),
        [sentence],
        "the fetch's answer is taken"
    );
}

/// A view on review-and-ship, whose draft over `r1` is kept, chosen in the picker with `list`
/// as the list's answers (none: offline).
fn draft_chosen(cx: &mut TestAppContext, list_answers: Vec<FlowReply>) -> View {
    let connected = !list_answers.is_empty();
    let view = View::open(cx, connected, |folder| {
        let draft = Draft::new(
            Some(helmsmith_desktop_app::app::flows_keep::Saved {
                revision: "r1".into(),
                flow: A(),
            }),
            B(),
            chrono::Utc::now(),
        );
        files(folder).write_draft(RS, Some(&draft));
    });
    for answer in list_answers {
        view.fake.queue_list(answer);
    }
    click(cx, view.window(), flows_button());
    view.fake
        .queue(FlowReply::refused(503, "flows_unavailable", "Not now."));
    view.open_card(cx, RS);
    view.ready(cx);
    view
}

fn delete_offered(cx: &mut TestAppContext, view: &View) -> bool {
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_DELETE_ID);
    drawn(cx, view.window(), FLOW_SHEET_SENTENCE_ID)
}

#[gpui_kit::test]
fn delete_is_off_until_the_list_is_read(cx: &mut TestAppContext) {
    let offline = draft_chosen(cx, Vec::new());
    assert!(!delete_offered(cx, &offline), "offline, Delete is off");
    assert_eq!(
        offline.draft(cx, RS).map(|d| d.flow),
        Some(B()),
        "the edits stay"
    );
    let refused = || FlowReply::refused(503, "flows_unavailable", "Not now.");
    let failed = draft_chosen(cx, vec![refused(), refused()]);
    assert!(!delete_offered(cx, &failed), "with the list refused, too");
    assert_eq!(failed.draft(cx, RS).map(|d| d.flow), Some(B()));
    assert!(
        failed
            .fake
            .calls()
            .iter()
            .all(|c| !matches!(c, FlowCall::Delete(..))),
        "nothing was sent"
    );
}

#[gpui_kit::test]
fn the_delete_question_warns_of_kept_edits(cx: &mut TestAppContext) {
    let listed = || FlowReply::List(list(vec![summary(RS, "r1")]));
    // The list is read, the flow's own read fails: its edits are still kept here.
    let view = draft_chosen(cx, vec![listed(), listed()]);
    assert!(
        delete_offered(cx, &view),
        "with the list read, Delete is on"
    );
    assert_eq!(
        view.texts_in(cx, FLOW_SHEET_SENTENCE_ID),
        [delete_question(RS, true)]
    );
}

#[gpui_kit::test]
fn more_works_from_the_keyboard(cx: &mut TestAppContext) {
    use helmsmith_flows_desktop::views::flow_picker::FLOW_MORE_LIST_ID;
    let view = on_a(cx);
    click(cx, view.window(), FLOW_MORE_ID);
    assert!(drawn(cx, view.window(), FLOW_MORE_LIST_ID));
    view.press(cx, "escape");
    assert!(
        !drawn(cx, view.window(), FLOW_MORE_LIST_ID),
        "Esc closes it"
    );
    assert!(
        focused(cx, &view, FLOW_MORE_ID),
        "and gives the keyboard back"
    );
    view.press(cx, "enter");
    assert!(
        drawn(cx, view.window(), FLOW_MORE_LIST_ID),
        "Enter opens it"
    );
    // Duplicate, Import, Export, Fetch: Down three times reaches Fetch.
    for _ in 0..3 {
        view.press(cx, "down");
    }
    view.fake
        .queue(FlowReply::refused(409, "no_remote", "No remote."));
    view.press(cx, "enter");
    assert!(
        view.fake.calls().contains(&FlowCall::Fetch),
        "Enter runs the entry"
    );
}

#[gpui_kit::test]
fn a_press_outside_closes_the_lists(cx: &mut TestAppContext) {
    use helmsmith_flows_desktop::views::flow_picker::{
        FLOW_MORE_LIST_ID, FLOW_POPOVER_BACKDROP_ID,
    };
    let view = on_two(cx);
    click(cx, view.window(), switcher_id(FLOWS));
    click(cx, view.window(), switcher_backdrop_id(FLOWS));
    assert!(!drawn(cx, view.window(), switcher_list_id(FLOWS)));
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_POPOVER_BACKDROP_ID);
    assert!(!drawn(cx, view.window(), FLOW_MORE_LIST_ID));
}

#[gpui_kit::test]
fn a_failure_with_no_answer_says_so_plainly(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.fake.queue(FlowReply::Failed(
        helmsmith_desktop_app::app::link::LinkError::NotConnected,
    ));
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_FETCH_ID);
    assert_eq!(
        view.texts_in(cx, FLOW_NOTICE_ID),
        [helmsmith_flows_desktop::views::flow_picker::NO_ANSWER]
    );
}

#[gpui_kit::test]
fn a_switch_the_editor_holds_keeps_the_page_and_names_the_flow_shown(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let (first, kind) = view.page();
    view.press(cx, "cmd-]");
    let ask = view
        .last_ask(first)
        .unwrap_or_else(|| panic!("the editor asks the page first"));
    assert!(view.on_page(cx), "the page stays");
    assert!(!view.closed_page(first));
    assert_eq!(
        view.title(cx).as_deref(),
        Some("Flow: implement-and-review"),
        "the switcher names the flow still shown"
    );
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.answer(cx, &kind, 1, ask, version(IR, &["start"]), false);
    view.ready(cx);
    assert!(view.closed_page(first));
    assert_eq!(view.title(cx).as_deref(), Some("Flow: review-and-ship"));
}

#[gpui_kit::test]
fn cmd_brackets_from_the_description_field_step_through_the_flows(cx: &mut TestAppContext) {
    let view = on_two(cx);
    click(cx, view.window(), FLOW_DESCRIPTION_ID);
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.press(cx, "cmd-]");
    answer_last(cx, &view, version(IR, &["start"]));
    view.ready(cx);
    assert_eq!(view.title(cx).as_deref(), Some("Flow: review-and-ship"));
    view.fake
        .queue(FlowReply::Record(record(version(IR, &["start"]), "r1")));
    view.press(cx, "cmd-[");
    answer_last(cx, &view, A());
    view.ready(cx);
    assert_eq!(
        view.title(cx).as_deref(),
        Some("Flow: implement-and-review"),
        "⌘[ wraps back"
    );
}

#[gpui_kit::test]
fn open_flow_from_elsewhere_opens_its_page(cx: &mut TestAppContext) {
    let view = on_two(cx);
    click(cx, view.window(), flows_button());
    assert!(!view.view_open(cx), "the view is left");
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    answer_last(cx, &view, version(IR, &["start"]));
    view.ready(cx);
    assert!(view.on_page(cx), "the view opens on its page");
    assert_eq!(view.title(cx).as_deref(), Some("Flow: review-and-ship"));
}

#[gpui_kit::test]
fn a_flow_asked_for_before_the_view_was_made_opens_on_its_page(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |_| {});
    view.fake.queue_list(FlowReply::List(list(vec![
        summary(IR, "r1"),
        summary(RS, "r1"),
    ])));
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    view.ready(cx);
    assert!(view.on_page(cx), "the view opens on its page");
    assert_eq!(view.last_open(), (1, A()));
    assert_eq!(view.reads_of(IR), 0);
    assert!(
        focused(cx, &view, FLOW_VIEW_ID),
        "the page has the keyboard"
    );
}

#[gpui_kit::test]
fn back_to_the_cards_asks_for_the_text_being_typed(cx: &mut TestAppContext) {
    let view = on_a(cx);
    let (id, kind) = view.page();
    click(cx, view.window(), crumb_id(FLOWS));
    assert!(!view.on_page(cx));
    let ask = view
        .last_ask(id)
        .unwrap_or_else(|| panic!("the field being typed in is asked for"));
    view.answer(cx, &kind, 1, ask, B(), true);
    assert_eq!(view.draft(cx, RS).map(|d| d.flow), Some(B()));
    assert!(
        view.texts_of(cx, card(RS))
            .contains(&"main · Unsaved changes".to_owned()),
        "the card says so at once"
    );
}

#[gpui_kit::test]
fn the_view_reopens_on_its_cards_with_the_last_flow_under_the_cursor(cx: &mut TestAppContext) {
    let view = on_two(cx);
    click(cx, view.window(), crumb_id(FLOWS));
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.open_card(cx, RS);
    answer_last(cx, &view, version(IR, &["start"]));
    view.ready(cx);
    click(cx, view.window(), flows_button());
    view.fake.queue_list(FlowReply::List(list(vec![
        summary(IR, "r1"),
        summary(RS, "r1"),
    ])));
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    click(cx, view.window(), flows_button());
    assert!(!view.on_page(cx), "the cards");
    assert_eq!(view.cursor(cx), 2, "review-and-ship's card");
}

#[gpui_kit::test]
fn new_flow_from_the_cards_while_a_flow_is_held_gives_its_page_the_keyboard(
    cx: &mut TestAppContext,
) {
    let view = on_two(cx);
    click(cx, view.window(), crumb_id(FLOWS));
    click(cx, view.window(), add_card_id(FLOWS));
    view.fake.queue(not_found());
    make_new(cx, &view, "made", None);
    answer_last(cx, &view, version(IR, &["start"]));
    view.ready(cx);
    assert!(view.on_page(cx), "the new draft's page shows");
    assert_eq!(view.title(cx).as_deref(), Some("Flow: made •"));
    assert!(
        focused(cx, &view, FLOW_VIEW_ID),
        "the page has the keyboard"
    );
}
