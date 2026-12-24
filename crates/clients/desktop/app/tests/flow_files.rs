//! Import, Export and Open pull request in the Flows view. Headless (`#[gpui_kit::test]`),
//! with the flows' commands, the pages and the file dialogs faked: no system dialog opens.

mod common;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use common::flow_view::*;
use common::flows::{list, summary, FlowCall, FlowReply};
use common::steps::{click, drawn};
use futures::FutureExt as _;
use gpui_kit::TestAppContext;
use helmsmith_desktop_app::app::views::full_view_frame::ids::crumb_id;
use helmsmith_flows_desktop::views::flow_files::{
    kept_line, EXPORT_FAILED, FLOW_EXPORT_ID, FLOW_IMPORT_ID, FLOW_OPEN_LINK_ID,
    FLOW_PULL_REQUEST_ID, FLOW_QUESTION_ID, FLOW_QUESTION_OK_ID, PULL_REQUEST_OPENED,
};
use helmsmith_flows_desktop::views::flow_picker::{FLOW_MORE_ID, FLOW_NOTICE_ID};
use helmsmith_flows_desktop::FlowFileDialogs;
use helmsmith_flows_model::editor::texts;
use helmsmith_flows_model::files::export_bytes;
use helmsmith_protocol::flow::{FlowPlace, FlowPullRequestAnswer};
use serde_json::{json, Value};

/// File dialogs that answer `open` and `save`, and count how often each was shown.
fn dialogs(
    open: Option<PathBuf>,
    save: Option<PathBuf>,
) -> (FlowFileDialogs, Rc<RefCell<Vec<String>>>) {
    let shown = Rc::new(RefCell::new(Vec::new()));
    let (opened, saved) = (shown.clone(), shown.clone());
    let dialogs = FlowFileDialogs {
        open: Rc::new(move |_| {
            opened.borrow_mut().push("open".into());
            let answer = open.clone();
            async move { Ok(answer) }.boxed_local()
        }),
        save: Rc::new(move |name, _| {
            saved.borrow_mut().push(format!("save {name}"));
            let answer = save.clone();
            async move { Ok(answer) }.boxed_local()
        }),
    };
    (dialogs, shown)
}

/// A view given `dialogs`, on the flows `listed`, showing the first, holding `first`.
fn opened_with(
    cx: &mut TestAppContext,
    folder: &Path,
    dialogs: Option<FlowFileDialogs>,
    listed: Vec<helmsmith_protocol::flow::FlowSummary>,
    first: Value,
) -> View {
    let view = View::open_with(cx, true, folder, dialogs);
    let opens = listed
        .iter()
        .filter(|flow| !flow.deleted)
        .map(|flow| flow.id.clone())
        .min()
        .unwrap_or_else(|| panic!("a flow that opens"));
    view.fake.queue_list(FlowReply::List(list(listed)));
    view.fake.queue(FlowReply::Record(record(first, "r1")));
    click(cx, view.window(), flows_button());
    view.open_card(cx, &opens);
    view.ready(cx);
    view
}

fn write(path: &Path, value: &Value) {
    std::fs::write(path, value.to_string()).unwrap_or_else(|e| panic!("write a file: {e}"));
}

fn import(cx: &mut TestAppContext, view: &View) {
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_IMPORT_ID);
}

#[gpui_kit::test]
fn import_opens_the_first_as_a_draft(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let file = dir.path().join("two.json");
    write(
        &file,
        &json!({ "flows": [version("alpha", &["start"]), version("beta", &["start"])] }),
    );
    let (given, _) = dialogs(Some(file), None);
    let view = opened_with(cx, dir.path(), Some(given), vec![summary(RS, "r1")], A());
    view.fake
        .queue(FlowReply::refused(404, "flow_not_found", "No flow."));
    import(cx, &view);
    for id in ["alpha", "beta"] {
        let draft = view.draft(cx, id).unwrap_or_else(|| panic!("{id} is kept"));
        assert!(draft.base.is_none(), "never saved");
    }
    let (id, kind) = view.page();
    let ask = view.last_ask(id);
    if let Some(ask) = ask {
        view.answer(cx, &kind, 1, ask, A(), false);
    }
    view.ready(cx);
    assert_eq!(
        view.last_open(),
        (1, version("alpha", &["start"])),
        "the first is shown"
    );
}

#[gpui_kit::test]
fn importing_a_kept_id_shows_both(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let file = dir.path().join("one.json");
    write(&file, &B());
    let (given, _) = dialogs(Some(file), None);
    let view = opened_with(
        cx,
        dir.path(),
        Some(given),
        vec![summary(IR, "r1"), summary(RS, "r1")],
        version(IR, &["start"]),
    );
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    import(cx, &view);
    let (id, kind) = view.pages_opened()[0].clone();
    if let Some(ask) = view.last_ask(id) {
        view.answer(cx, &kind, 1, ask, version(IR, &["start"]), false);
    }
    view.ready(cx);
    assert!(
        view.texts_in(cx, "flow-banner")
            .contains(&texts::CONFLICT.to_owned()),
        "nothing is saved over unasked"
    );
}

#[gpui_kit::test]
fn an_import_never_replaces_unsaved_edits(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let file = dir.path().join("one.json");
    write(&file, &C());
    let (given, _) = dialogs(Some(file), None);
    let view = opened_with(cx, dir.path(), Some(given), vec![summary(RS, "r1")], A());
    view.edit(cx, 1, B());
    import(cx, &view);
    assert_eq!(
        view.draft(cx, RS).map(|d| d.flow),
        Some(B()),
        "the edits stay"
    );
    assert_eq!(view.texts_in(cx, FLOW_NOTICE_ID), [kept_line(RS)]);
}

#[gpui_kit::test]
fn export_writes_what_is_on_screen(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let target = dir.path().join("out.flow.json");
    let (given, shown) = dialogs(None, Some(target.clone()));
    let view = opened_with(cx, dir.path(), Some(given), vec![summary(RS, "r1")], A());
    view.edit(cx, 1, B());
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_EXPORT_ID);
    let (id, kind) = view.page();
    let ask = view
        .last_ask(id)
        .unwrap_or_else(|| panic!("the page is asked first"));
    view.answer(cx, &kind, 1, ask, B(), false);
    common::steps::frame(cx, view.window());
    assert_eq!(*shown.borrow(), ["save review-and-ship.flow.json"]);
    let written = std::fs::read(&target).unwrap_or_else(|e| panic!("the file: {e}"));
    assert_eq!(written, export_bytes(&B()));
}

#[gpui_kit::test]
fn a_cancelled_dialog_does_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let (given, shown) = dialogs(None, None);
    let view = opened_with(cx, dir.path(), Some(given), vec![summary(RS, "r1")], A());
    let pages = view.pages_opened().len();
    import(cx, &view);
    assert_eq!(*shown.borrow(), ["open"]);
    assert_eq!(view.pages_opened().len(), pages, "nothing was shown");
    assert!(view.texts_in(cx, FLOW_NOTICE_ID).is_empty());
}

fn on_branch(id: &str) -> helmsmith_protocol::flow::FlowSummary {
    let mut row = summary(id, "r1");
    row.place = FlowPlace::Branch;
    row.branch = Some(format!("flows/{id}"));
    row
}

#[gpui_kit::test]
fn a_public_repository_is_asked_about_once(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let view = opened_with(cx, dir.path(), None, vec![on_branch(RS)], A());
    let question = "octo/alpha is public. Open the pull request anyway?";
    view.fake
        .queue(FlowReply::refused(409, "public_not_acknowledged", question));
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_PULL_REQUEST_ID);
    assert!(view
        .texts_in(cx, FLOW_QUESTION_ID)
        .contains(&question.to_owned()));
    view.fake
        .queue(FlowReply::PullRequest(FlowPullRequestAnswer {
            url: "https://github.com/octo/alpha/pull/7".into(),
        }));
    click(cx, view.window(), FLOW_QUESTION_OK_ID);
    let calls = view.fake.calls();
    assert!(calls.contains(&FlowCall::PullRequest(RS.into(), false)));
    assert!(calls.contains(&FlowCall::PullRequest(RS.into(), true)));
    assert!(view
        .texts_in(cx, FLOW_QUESTION_ID)
        .contains(&PULL_REQUEST_OPENED.to_owned()));
    assert!(
        drawn(cx, view.window(), FLOW_OPEN_LINK_ID),
        "opened only by a click"
    );
}

#[gpui_kit::test]
fn a_pull_request_refusal_is_shown(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let view = opened_with(cx, dir.path(), None, vec![on_branch(RS)], A());
    let sentence = "No git host is signed in.";
    view.fake
        .queue(FlowReply::refused(409, "host_missing", sentence));
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_PULL_REQUEST_ID);
    assert_eq!(view.texts_in(cx, FLOW_NOTICE_ID), [sentence]);
}

#[gpui_kit::test]
fn a_deleted_flow_s_card_offers_its_pull_request_and_keeps_the_cards(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let mut gone = on_branch("gone");
    gone.deleted = true;
    let view = opened_with(cx, dir.path(), None, vec![gone, summary(RS, "r1")], A());
    click(cx, view.window(), crumb_id(FLOWS));
    assert!(
        view.texts_of(cx, card("gone"))
            .contains(&"Deleted, not merged".to_owned()),
        "the card says what it is"
    );
    view.open_card(cx, "gone");
    assert!(!view.on_page(cx), "the cards stay");
    assert!(
        view.fake
            .calls()
            .iter()
            .all(|c| !matches!(c, FlowCall::PullRequest(..))),
        "nothing is pushed by the card alone"
    );
    assert!(view
        .texts_in(cx, FLOW_QUESTION_ID)
        .contains(&"This pushes branch flows/gone and opens a pull request.".to_owned()));
    view.fake
        .queue(FlowReply::PullRequest(FlowPullRequestAnswer {
            url: "https://github.com/octo/alpha/pull/8".into(),
        }));
    click(cx, view.window(), FLOW_QUESTION_OK_ID);
    assert!(view
        .fake
        .calls()
        .contains(&FlowCall::PullRequest("gone".into(), false)));
    assert_eq!(view.reads_of("gone"), 0, "it does not open");
}

#[gpui_kit::test]
fn with_no_dialogs_given_no_dialog_opens(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let view = opened_with(cx, dir.path(), None, vec![summary(RS, "r1")], A());
    import(cx, &view);
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_EXPORT_ID);
    // Were the page asked first, its answer would come before a save dialog.
    let (id, kind) = view.page();
    if let Some(ask) = view.last_ask(id) {
        view.answer(cx, &kind, 1, ask, A(), false);
    }
    assert!(!cx.did_prompt_for_paths(), "no open dialog");
    assert!(!cx.did_prompt_for_new_path(), "no save dialog");
}

/// File dialogs whose save dialog answers `save`.
fn saving(save: Result<Option<PathBuf>, String>) -> FlowFileDialogs {
    FlowFileDialogs {
        open: Rc::new(|_| async { Ok(None) }.boxed_local()),
        save: Rc::new(move |_, _| {
            let answer = save.clone();
            async move { answer }.boxed_local()
        }),
    }
}

fn export(cx: &mut TestAppContext, view: &View) {
    click(cx, view.window(), FLOW_MORE_ID);
    click(cx, view.window(), FLOW_EXPORT_ID);
    let (id, kind) = view.page();
    let ask = view
        .last_ask(id)
        .unwrap_or_else(|| panic!("the page is asked first"));
    view.answer(cx, &kind, 1, ask, A(), false);
    common::steps::frame(cx, view.window());
}

#[gpui_kit::test]
fn an_export_that_fails_says_so(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let failing = saving(Err("the dialog failed".into()));
    let view = opened_with(cx, dir.path(), Some(failing), vec![summary(RS, "r1")], A());
    export(cx, &view);
    assert_eq!(view.texts_in(cx, FLOW_NOTICE_ID), [EXPORT_FAILED]);

    let nowhere = dir.path().join("no-such-folder").join("out.flow.json");
    let view = opened_with(
        cx,
        dir.path(),
        Some(saving(Ok(Some(nowhere)))),
        vec![summary(RS, "r1")],
        A(),
    );
    export(cx, &view);
    assert_eq!(
        view.texts_in(cx, FLOW_NOTICE_ID),
        [EXPORT_FAILED],
        "a write that fails, too"
    );
}

#[gpui_kit::test]
fn a_file_over_the_limit_is_refused(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let file = dir.path().join("big.json");
    let bytes = vec![
        b' ';
        usize::try_from(helmsmith_flows_model::files::MAX_IMPORT_BYTES).unwrap_or(0)
            + 1
    ];
    std::fs::write(&file, bytes).unwrap_or_else(|e| panic!("{e}"));
    let (given, _) = dialogs(Some(file), None);
    let view = opened_with(cx, dir.path(), Some(given), vec![summary(RS, "r1")], A());
    import(cx, &view);
    assert_eq!(
        view.texts_in(cx, FLOW_NOTICE_ID),
        [helmsmith_flows_model::files::TOO_LARGE]
    );
}

#[gpui_kit::test]
fn importing_the_flow_shown_shows_both(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
    let file = dir.path().join("one.json");
    write(&file, &B());
    let (given, _) = dialogs(Some(file), None);
    let view = opened_with(cx, dir.path(), Some(given), vec![summary(RS, "r1")], A());
    let (first, kind) = view.page();
    view.fake.queue(FlowReply::Record(record(A(), "r1")));
    import(cx, &view);
    if let Some(ask) = view.last_ask(first) {
        view.answer(cx, &kind, 1, ask, A(), false);
    }
    assert_ne!(view.page().0, first, "shown anew");
    view.ready(cx);
    assert!(
        view.texts_in(cx, "flow-banner")
            .contains(&texts::CONFLICT.to_owned()),
        "the file's version beside the saved one"
    );
}
