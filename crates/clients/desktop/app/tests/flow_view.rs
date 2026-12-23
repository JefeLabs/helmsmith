//! The Flows view: the button on the left opens it over the center, it shows one flow at a
//! time in a page of its own, and runs that flow's editor. Headless (`#[gpui_kit::test]`),
//! with the flows' commands faked (`FakeFlows`), the pages faked (`FakePages`), whose test speaks
//! as the page, and the pages' host recording. Flows are made up: `implement-and-review`,
//! `review-and-ship`.

mod common;

use common::flow_view::*;
use common::flows::{list, summary, FlowCall, FlowReply};
use common::steps::{click, disabled, drawn, frame, with_window};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{TestAppContext, VisualTestContext};
use helmsmith_center_host::{HostCall, PageMessage, PageNews};
use helmsmith_desktop_app::app::views::full_view_frame::ids::{
    add_card_id, explainer_id, notes_id, try_again_id,
};
use helmsmith_flows_desktop::views::flow_panel::{
    banner_button_id, close_flow, flow_on_screen, FLOW_DISCARD_ID, FLOW_PLACE_ID, FLOW_PROBLEM_ID,
    FLOW_SAVE_ID, FLOW_TYPED_ID, LIST_FAILED,
};
use helmsmith_flows_model::card_vm::FLOWS_EXPLAINER;
use helmsmith_flows_model::editor::{texts, BannerAction};
use helmsmith_protocol::flow::{FlowProblem, FlowRecord, SaveFlowRequest};
use helmsmith_protocol::flow_page::{FlowPageEvent, FlowPageMessage};

// ----------------------------------------------------------- reading and saving

#[gpui_kit::test]
fn a_flow_is_read_and_opened_in_its_page(cx: &mut TestAppContext) {
    let view = on_a(cx);
    assert_eq!(
        view.fake.calls()[..2],
        [FlowCall::List, FlowCall::Read(RS.into())]
    );
    assert_eq!(view.last_open(), (1, A()));
    assert_eq!(view.title(cx).as_deref(), Some("review-and-ship"));
    assert_eq!(view.texts_in(cx, FLOW_PLACE_ID), ["main"]);
}

#[gpui_kit::test]
fn save_asks_the_page_then_puts_with_the_revision(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    view.fake.queue(FlowReply::Record(record(B(), "r2")));
    save_with(cx, &view, B());
    assert_eq!(
        view.saves(),
        [(
            RS.to_owned(),
            SaveFlowRequest {
                flow: B(),
                base_revision: Some("r1".into()),
                replace: false
            }
        )]
    );
    assert_eq!(view.title(cx).as_deref(), Some("review-and-ship"));
    assert!(view.draft(cx, RS).is_none(), "saved: no draft");
}

#[gpui_kit::test]
fn cmd_s_saves(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    let (id, _) = view.page();
    view.press(cx, "cmd-s");
    assert!(
        view.last_ask(id).is_some(),
        "⌘S asks the page, as Save does"
    );
}

#[gpui_kit::test]
fn cmd_s_saves_right_after_the_button(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    view.fake.queue(FlowReply::Record(record(B(), "r2")));
    save_with(cx, &view, B());
    view.edit(cx, 1, C());
    let (id, _) = view.page();
    let before = view.last_ask(id);
    view.press(cx, "cmd-s");
    assert_ne!(
        view.last_ask(id),
        before,
        "the keys work with the button focused"
    );
}

#[gpui_kit::test]
fn a_refusal_is_shown_in_the_view(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    let sentence = "A flow has at most 100 steps; this one has 101.";
    view.fake
        .queue(FlowReply::refused(422, "invalid_flow", sentence));
    save_with(cx, &view, B());
    assert_eq!(
        view.texts_in(cx, FLOW_PROBLEM_ID),
        [sentence],
        "in the daemon's words"
    );
    assert_eq!(
        view.draft(cx, RS).map(|d| d.flow),
        Some(B()),
        "the edits stay"
    );
}

#[gpui_kit::test]
fn an_invalid_saved_version_is_replaced_only_when_confirmed(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    let sentence = "The saved file is not a valid flow.";
    view.fake
        .queue(FlowReply::refused(409, "flow_replace_needed", sentence));
    save_with(cx, &view, B());
    assert_eq!(view.saves().len(), 1);
    let banner = view.texts_in(cx, "flow-banner");
    assert!(
        banner.contains(&format!("{sentence} {}", texts::REPLACE_LOST)),
        "{banner:?}"
    );
    view.fake.queue(FlowReply::Record(record(B(), "r2")));
    click(cx, view.window(), banner_button_id(BannerAction::Replace));
    let saves = view.saves();
    assert_eq!(saves.len(), 2);
    assert!(saves[1].1.replace, "the second PUT replaces");
}

#[gpui_kit::test]
fn a_newer_helmsmith_s_flow_is_read_only(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |_| {});
    view.fake
        .queue_list(FlowReply::List(list(vec![summary(RS, "r1")])));
    let sentence = "This flow was saved by a newer Helmsmith.";
    view.fake.queue(FlowReply::Record(FlowRecord {
        read_only: true,
        problem: Some(FlowProblem {
            path: "version".into(),
            message: sentence.into(),
        }),
        ..record(A(), "r1")
    }));
    click(cx, view.window(), flows_button());
    view.open_card(cx, RS);
    view.ready(cx);
    let (id, _) = view.page();
    let opened = view.told(id);
    assert!(
        matches!(
            opened.as_slice(),
            [FlowPageEvent::Open {
                read_only: true,
                ..
            }]
        ),
        "{opened:?}"
    );
    assert_eq!(view.texts_in(cx, FLOW_PROBLEM_ID), [sentence]);
    view.press(cx, "cmd-s");
    assert_eq!(view.last_ask(id), None, "nothing to save");
}

#[gpui_kit::test]
fn flows_changed_with_edits_shows_both_and_keeps_mine(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    view.fake.queue(FlowReply::Record(record(C(), "r2")));
    view.flows_changed(cx, 2);
    let (id, _) = view.page();
    let told = view.told(id);
    assert!(
        matches!(told.last(), Some(FlowPageEvent::Compare { .. })),
        "both versions: {told:?}"
    );
    assert!(view
        .texts_in(cx, "flow-banner")
        .contains(&texts::CONFLICT.to_owned()));
    click(cx, view.window(), banner_button_id(BannerAction::KeepMine));
    let told = view.told(id);
    assert!(
        matches!(told.last(), Some(FlowPageEvent::EndCompare { .. })),
        "{told:?} {:?}",
        view.texts_in(cx, "flow-banner")
    );
    assert!(view
        .texts_in(cx, "flow-banner")
        .contains(&texts::KEPT_MINE.to_owned()));
    assert_eq!(view.draft(cx, RS).map(|d| d.flow), Some(B()));
}

#[gpui_kit::test]
fn flows_changed_without_edits_shows_the_new_version(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.fake.queue(FlowReply::Record(record(C(), "r2")));
    view.flows_changed(cx, 2);
    assert_eq!(view.last_open(), (2, C()));
    assert!(view.texts_in(cx, "flow-banner").is_empty());
}

#[gpui_kit::test]
fn the_header_names_the_flow_and_marks_unsaved_edits(cx: &mut TestAppContext) {
    let view = on_a(cx);
    assert_eq!(view.title(cx).as_deref(), Some("review-and-ship"));
    assert!(disabled(cx, view.window(), FLOW_DISCARD_ID));
    view.edit(cx, 1, B());
    assert_eq!(
        view.title(cx).as_deref(),
        Some("review-and-ship"),
        "the crumb names the flow alone"
    );
    assert!(
        !disabled(cx, view.window(), FLOW_DISCARD_ID),
        "edits to discard"
    );
    click(cx, view.window(), FLOW_DISCARD_ID);
    assert!(disabled(cx, view.window(), FLOW_DISCARD_ID));
    assert_eq!(
        view.last_open(),
        (2, A()),
        "Discard edits shows the saved version"
    );
}

#[gpui_kit::test]
fn a_press_in_its_page_makes_no_tab_active(cx: &mut TestAppContext) {
    let view = on_a(cx);
    let (id, _) = view.page();
    let active = |cx: &mut TestAppContext| {
        cx.read(|cx| {
            view.shell
                .state
                .read(cx)
                .services()
                .tabs
                .read(cx)
                .active_tab()
        })
    };
    let before = active(cx);
    view.host.borrow().page_activated(id);
    frame(cx, view.window());
    assert_eq!(active(cx), before, "no tab becomes active");
    assert!(view.view_open(cx), "the view stays open");
}

// ------------------------------------------------------------ one flow after another

#[gpui_kit::test]
fn showing_another_flow_keeps_the_edits(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let first = version(IR, &["start"]);
    let edited = version(IR, &["start", "build"]);
    let (first_id, first_kind) = view.page();
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    let ask = view
        .last_ask(first_id)
        .unwrap_or_else(|| panic!("the page is asked first"));
    view.answer(cx, &first_kind, 1, ask, edited.clone(), false);
    assert_eq!(
        view.draft(cx, IR).map(|d| d.flow),
        Some(edited.clone()),
        "the edit is kept"
    );
    assert_eq!(view.pages_opened().len(), 2);
    view.ready(cx);
    assert_eq!(view.last_open(), (1, A()));

    view.fake.queue(FlowReply::Record(record(first, "r1")));
    view.show(cx, IR);
    let (second_id, second_kind) = view.page();
    let _ = second_id;
    let (rs_id, rs_kind) = view.pages_opened()[1].clone();
    let ask = view.last_ask(rs_id).unwrap_or_else(|| panic!("asked"));
    view.answer(cx, &rs_kind, 1, ask, A(), false);
    let _ = second_kind;
    view.ready(cx);
    assert_eq!(view.last_open(), (1, edited), "the edits are back");
    let banner = view.texts_in(cx, "flow-banner");
    assert!(
        banner
            .iter()
            .any(|t| t.starts_with("Unsaved changes from ")),
        "{banner:?}"
    );
}

#[gpui_kit::test]
fn each_flow_shown_has_its_own_page(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let (first_id, first_kind) = view.page();
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    let ask = view.last_ask(first_id).unwrap_or_else(|| panic!("asked"));
    view.answer(cx, &first_kind, 1, ask, version(IR, &["start"]), false);
    let (second_id, second_kind) = view.page();
    assert_ne!(second_id, first_id, "another page");
    assert_ne!(second_kind, first_kind, "with another key");
    let closed = view
        .host
        .borrow()
        .calls()
        .iter()
        .any(|call| *call == HostCall::Close(first_id));
    assert!(closed, "the first page is closed");
}

#[gpui_kit::test]
fn a_late_edit_of_the_last_flow_never_lands_on_this_one(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let edited = version(IR, &["start", "build"]);
    let (first_id, first_kind) = view.page();
    view.edit(cx, 1, edited.clone());
    // Its save is sent and waits for the daemon.
    click(cx, view.window(), FLOW_SAVE_ID);
    let ask = view.last_ask(first_id).unwrap_or_else(|| panic!("asked"));
    view.answer(cx, &first_kind, 1, ask, edited.clone(), false);
    assert_eq!(view.fake.waiting(), 1, "the save waits");
    // Shown again, the close goes at once.
    view.show(cx, RS);
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    assert!(view.closed_page(first_id));
    view.ready(cx);
    assert_eq!(view.last_open(), (1, A()), "both flows at round 1");

    view.fake
        .answer(FlowReply::Record(record(version(IR, &["late"]), "r9")));
    frame(cx, view.window());
    let message = |message| PageNews::Said(PageMessage::Flow(message));
    view.say_on(
        cx,
        &first_kind,
        message(FlowPageMessage::Flow {
            round: 1,
            flow: version(RS, &["late"]),
            ask: None,
            unapplied: false,
        }),
    );
    view.say_on(
        cx,
        &first_kind,
        message(FlowPageMessage::Layout {
            round: 1,
            layout: Default::default(),
        }),
    );
    view.say_on(
        cx,
        &first_kind,
        message(FlowPageMessage::Typing {
            round: 1,
            text: Some("late".into()),
        }),
    );
    assert!(
        view.draft(cx, RS).is_none(),
        "nothing lands on the flow shown"
    );
    assert_eq!(
        view.draft(cx, IR).map(|d| d.flow),
        Some(edited),
        "nor on the last one's draft"
    );
    assert_eq!(view.title(cx).as_deref(), Some("review-and-ship"));
}

#[gpui_kit::test]
fn text_that_is_not_valid_keeps_this_flow_once(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let (first_id, first_kind) = view.page();
    view.show(cx, RS);
    let ask = view.last_ask(first_id).unwrap_or_else(|| panic!("asked"));
    view.answer(cx, &first_kind, 1, ask, version(IR, &["start"]), true);
    assert_eq!(view.pages_opened().len(), 1, "this flow stays");
    assert_eq!(view.texts_in(cx, FLOW_PROBLEM_ID), [texts::UNAPPLIED]);
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    assert_eq!(view.pages_opened().len(), 2, "choosing again goes on");
    view.ready(cx);
    assert_eq!(view.last_open(), (1, A()));
}

#[gpui_kit::test]
fn a_silent_page_does_not_block_showing_another_flow(cx: &mut TestAppContext) {
    let view = on_two(cx);
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    assert_eq!(view.pages_opened().len(), 1, "the page is asked first");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(2));
    frame(cx, view.window());
    assert_eq!(view.pages_opened().len(), 2, "silence closes it");
}

// -------------------------------------------------------------- leaving and ending

#[gpui_kit::test]
fn leaving_the_view_keeps_the_edits(cx: &mut TestAppContext) {
    let view = on_a(cx);
    let (id, kind) = view.page();
    click(cx, view.window(), flows_button());
    assert!(!view.view_open(cx), "left at once");
    let ask = view
        .last_ask(id)
        .unwrap_or_else(|| panic!("the field being typed in is asked for"));
    view.answer(cx, &kind, 1, ask, B(), true);
    assert_eq!(view.draft(cx, RS).map(|d| d.flow), Some(B()));
    assert!(view.texts_in(cx, FLOW_PROBLEM_ID).is_empty(), "no sentence");
}

#[gpui_kit::test]
fn edits_survive_a_restart(cx: &mut TestAppContext) {
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let open = |cx: &mut TestAppContext| {
        let view = View::open_at(cx, true, home.path());
        view.fake
            .queue_list(FlowReply::List(list(vec![summary(RS, "r1")])));
        view.fake.queue(FlowReply::Record(record(A(), "r1")));
        click(cx, view.window(), flows_button());
        view.open_card(cx, RS);
        view.ready(cx);
        view
    };
    let first = open(cx);
    first.edit(cx, 1, B());
    let shell = first.shell.shell.clone();
    shell.update(cx, |shell, cx| shell.shut_down(None, cx));
    let again = open(cx);
    assert_eq!(again.last_open(), (1, B()), "the edits from before");
    let banner = again.texts_in(cx, "flow-banner");
    assert!(
        banner
            .iter()
            .any(|t| t.starts_with("Unsaved changes from ")),
        "{banner:?}"
    );
}

#[gpui_kit::test]
fn a_page_that_ends_twice_keeps_the_edits_and_can_still_save(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    view.say(cx, PageNews::Ended { for_good: false });
    view.ready(cx);
    view.say(cx, PageNews::Ended { for_good: true });
    assert!(view
        .texts_in(cx, "flow-banner")
        .contains(&texts::STOPPED.to_owned()));
    view.fake.queue(FlowReply::Record(record(B(), "r2")));
    click(cx, view.window(), FLOW_SAVE_ID);
    assert_eq!(view.saves().last().map(|(_, r)| r.flow.clone()), Some(B()));
}

#[gpui_kit::test]
fn a_page_that_ended_twice_can_be_opened_again(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    view.say(
        cx,
        PageNews::Said(PageMessage::Flow(FlowPageMessage::Typing {
            round: 1,
            text: Some("half a prompt".into()),
        })),
    );
    view.say(cx, PageNews::Ended { for_good: true });
    let (first, _) = view.page();
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    click(cx, view.window(), banner_button_id(BannerAction::OpenAgain));
    let (second, _) = view.page();
    assert_ne!(first, second, "a new page");
    view.ready(cx);
    assert_eq!(view.last_open(), (1, B()), "with the edits");
    let typed = view.texts_in(cx, FLOW_TYPED_ID);
    assert!(typed.contains(&"half a prompt".to_owned()), "{typed:?}");
}

// ------------------------------------------------------------------------ opening

#[gpui_kit::test]
fn the_view_opens_on_its_cards_and_shows_no_flow_by_itself(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |_| {});
    let mut gone = summary("alpha", "r1");
    gone.deleted = true;
    view.fake.queue_list(FlowReply::List(list(vec![
        summary("zeta", "r1"),
        gone,
        summary("beta", "r1"),
    ])));
    click(cx, view.window(), flows_button());
    assert!(!view.on_page(cx));
    for id in ["alpha", "beta", "zeta"] {
        assert!(drawn(cx, view.window(), card(id)), "{id}'s card");
    }
    assert_eq!(
        view.cursor(cx),
        1,
        "the first card, once the list read after the view opened is in"
    );
    assert_eq!(view.reads_of("beta") + view.reads_of("zeta"), 0);
    assert!(view.pages_opened().is_empty());
}

#[gpui_kit::test]
fn opening_again_shows_the_cards_and_keeps_the_flow_it_held(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let (first_id, first_kind) = view.page();
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    let ask = view.last_ask(first_id).unwrap_or_else(|| panic!("asked"));
    view.answer(cx, &first_kind, 1, ask, version(IR, &["start"]), false);
    view.ready(cx);
    click(cx, view.window(), flows_button());
    view.fake.queue_list(FlowReply::List(list(vec![
        summary(IR, "r1"),
        summary(RS, "r1"),
    ])));
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    click(cx, view.window(), flows_button());
    assert!(!view.on_page(cx), "the view opens on its cards");
    assert_eq!(view.cursor(cx), 2, "the card of the flow last shown");
    view.press(cx, "enter");
    assert!(view.on_page(cx));
    assert_eq!(view.pages_opened().len(), 2, "the same page");
    assert_eq!(view.title(cx).as_deref(), Some("review-and-ship"));
    assert!(view.reads_of(RS) >= 2, "read again as it opens");
}

#[gpui_kit::test]
fn with_no_flows_it_says_so(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |_| {});
    view.fake.queue_list(FlowReply::List(list(Vec::new())));
    click(cx, view.window(), flows_button());
    assert_eq!(view.texts_of(cx, explainer_id(FLOWS)), [FLOWS_EXPLAINER]);
    assert!(drawn(cx, view.window(), add_card_id(FLOWS)));
    assert!(view.pages_opened().is_empty());
}

#[gpui_kit::test]
fn nothing_is_read_before_the_view_opens(cx: &mut TestAppContext) {
    let view = View::open(cx, true, |_| {});
    view.flows_changed(cx, 2);
    with_window(cx, view.window(), |window, _| window.activate_window());
    frame(cx, view.window());
    assert!(view.fake.calls().is_empty(), "{:?}", view.fake.calls());
}

#[gpui_kit::test]
fn offline_the_window_becoming_active_reads_nothing(cx: &mut TestAppContext) {
    let view = View::open(cx, false, |_| {});
    click(cx, view.window(), flows_button());
    assert_eq!(view.texts_of(cx, notes_id(FLOWS)), [LIST_FAILED]);
    assert!(drawn(cx, view.window(), try_again_id(FLOWS)));
    VisualTestContext::from_window(view.window().into(), cx).deactivate_window();
    with_window(cx, view.window(), |window, _| window.activate_window());
    frame(cx, view.window());
    assert!(view.fake.calls().is_empty(), "{:?}", view.fake.calls());
}

#[gpui_kit::test]
fn online_the_window_becoming_active_reads_again(cx: &mut TestAppContext) {
    let view = on_a(cx);
    let before = view.fake.calls().len();
    VisualTestContext::from_window(view.window().into(), cx).deactivate_window();
    view.fake
        .queue_list(FlowReply::List(list(vec![summary(RS, "r1")])));
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    with_window(cx, view.window(), |window, _| window.activate_window());
    frame(cx, view.window());
    let calls = view.fake.calls();
    assert_eq!(calls[before..], [FlowCall::List, FlowCall::Read(RS.into())]);
}

#[gpui_kit::test]
fn copy_and_close_from_outside_the_view(cx: &mut TestAppContext) {
    let view = on_two(cx);
    let services = view.services(cx);
    let (id, kind) = view.page();
    let copy = cx.update(|cx| flow_on_screen(IR, &services, cx));
    let Some(copy) = copy else {
        panic!("the flow shown answers");
    };
    assert!(
        cx.update(|cx| flow_on_screen(RS, &services, cx)).is_none(),
        "another does not"
    );
    let ask = view.last_ask(id).unwrap_or_else(|| panic!("asked"));
    let edited = version(IR, &["start", "build"]);
    view.answer(cx, &kind, 1, ask, edited.clone(), false);
    let handed = futures::executor::block_on(copy);
    assert_eq!(handed.map(|(flow, _)| flow), Some(edited));
    cx.update(|cx| close_flow(IR, &services, cx));
    frame(cx, view.window());
    assert!(view.closed_page(id), "closed at once");
    assert_eq!(view.reads_of(RS), 0, "no other flow is shown by itself");
    assert!(!view.on_page(cx), "the view is back on its cards");
}

#[gpui_kit::test]
fn a_page_that_reloads_gets_the_edits_back(cx: &mut TestAppContext) {
    let view = on_a(cx);
    view.edit(cx, 1, B());
    view.say(cx, PageNews::Ended { for_good: false });
    view.ready(cx);
    assert_eq!(view.last_open(), (2, B()), "opened anew with the edit");
    assert_eq!(view.pages_opened().len(), 1, "on the same page");
}

#[gpui_kit::test]
fn the_description_is_edited_in_the_header(cx: &mut TestAppContext) {
    use helmsmith_flows_desktop::views::flow_panel::FLOW_DESCRIPTION_ID;
    let view = on_a(cx);
    common::steps::type_into(cx, view.window(), FLOW_DESCRIPTION_ID, "Hello");
    let described = |cx: &mut TestAppContext| {
        view.draft(cx, RS).and_then(|d| {
            d.flow
                .get("description")
                .and_then(|v| v.as_str().map(str::to_owned))
        })
    };
    assert_eq!(described(cx).as_deref(), Some("Hello"));
    // Discard edits while the field has the keyboard: the field follows.
    click(cx, view.window(), FLOW_DISCARD_ID);
    with_window(cx, view.window(), |window, cx| window.input("x", cx));
    frame(cx, view.window());
    assert_eq!(
        described(cx).as_deref(),
        Some("x"),
        "the old text is gone from the field"
    );
}

#[gpui_kit::test]
fn notices_go_with_the_flow_shown(cx: &mut TestAppContext) {
    use helmsmith_flows_desktop::views::flow_picker::{
        FLOW_DELETE_ID, FLOW_MORE_ID, FLOW_NOTICE_ID, FLOW_SHEET_OK_ID,
    };
    let view = on_two(cx);
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_DELETE_ID);
    view.fake
        .queue(FlowReply::refused(409, "flow_changed", "It moved."));
    click(cx, view.window(), FLOW_SHEET_OK_ID);
    assert_eq!(view.texts_in(cx, FLOW_NOTICE_ID), ["It moved."]);
    let (id, kind) = view.page();
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    view.show(cx, RS);
    if let Some(ask) = view.last_ask(id) {
        view.answer(cx, &kind, 1, ask, version(IR, &["start"]), false);
    }
    assert!(
        view.texts_in(cx, FLOW_NOTICE_ID).is_empty(),
        "said of the flow that went"
    );
}
