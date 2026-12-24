//! A routine's form in the Routines view: New routine and Edit save the whole
//! routine by the app; a refusal and a silence are said and keep the text;
//! Delete asks; a change or a delete elsewhere while editing keeps the text
//! and says so; the form outlives the view; Escape keeps the draft, Cancel
//! drops it; and the keyboard.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::monitors::event;
use common::routines::{
    api_error, at, new_routine, open_first, routine, spec, studio_with_laptop, FakeRoutines,
    RoutineCommand,
};
use common::steps::{click, dialog_open, drawn, frame, label_of, name_of, with_window};
use common::ui::{open_shell_options, show_runtime};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ElementId, Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::shell_state::ShellState;
use helmsmith_desktop_app::app::views::routine_form::{
    RoutineForm, ADVANCED_ID, CANCEL_ID, CHANGED_ID, HOW_ID, KIND_ID, REPOSITORY_ID, SAID_ID,
    SAVE_ID, WHEN_ID,
};
use helmsmith_desktop_app::app::views::routines_view::{
    RoutinesView, DELETE_CONFIRM_ID, DETAIL_DELETE_ID, DETAIL_EDIT_ID, DETAIL_LABEL_ID,
    ROUTINES_VIEW,
};
use helmsmith_desktop_app::app::views::routines_watch::REREAD_GAP;
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::routine::{ChangedBy, Routine, SaveRoutine};
use helmsmith_routines_model::form_vm::{
    AS_SEND_CHOOSES, CHANGED_ELSEWHERE_TEXT, DELETED_ELSEWHERE_TEXT, SAVE_SILENT_TEXT,
};

const BUTTON: &str = "full-view-routines";
const TIMEOUT: Duration = Duration::from_secs(5);

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    fake: FakeRoutines,
}

fn open(cx: &mut TestAppContext, routines: Vec<Routine>) -> Opened {
    let fake = FakeRoutines::listing(routines, "2027-01-10T09:00:00Z");
    let mut options = ShellOptions {
        routine_commands: Some(Rc::new(fake.clone())),
        command_timeout: Some(TIMEOUT),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 1400.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let (list, studio, laptop, _) = studio_with_laptop();
    show_runtime(cx, &state, &list, &studio, &laptop);
    frame(cx, window);
    open_first(cx, window, &shell);
    Opened {
        window,
        shell,
        state,
        fake,
    }
}

fn view(cx: &mut TestAppContext, opened: &Opened) -> Entity<RoutinesView> {
    let made = opened
        .shell
        .read_with(cx, |shell, _| shell.full_view_made(ROUTINES_VIEW));
    made.and_then(|view| view.downcast::<RoutinesView>().ok())
        .unwrap_or_else(|| panic!("the Routines view was made"))
}

fn form(cx: &mut TestAppContext, opened: &Opened) -> Option<Entity<RoutineForm>> {
    let view = view(cx, opened);
    view.read_with(cx, |view, _| view.form().cloned())
}

fn shown_form(cx: &mut TestAppContext, opened: &Opened) -> Entity<RoutineForm> {
    form(cx, opened).unwrap_or_else(|| panic!("the form is shown"))
}

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

fn type_text(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) {
    with_window(cx, window, |window, cx| window.input(text, cx));
    frame(cx, window);
}

/// Replaces what the box with the keyboard holds with `text`.
fn retype(cx: &mut TestAppContext, window: WindowHandle<Root>, text: &str) {
    press(cx, window, "cmd-a");
    press(cx, window, "backspace");
    type_text(cx, window, text);
}

fn focused(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .is_some_and(|e| e.focused() == Some(true))
    })
}

fn label_focused(cx: &mut TestAppContext, opened: &Opened) -> bool {
    let form = shown_form(cx, opened);
    with_window(cx, opened.window, |window, cx| {
        form.read(cx).label_focus(cx).is_focused(window)
    })
}

fn label_text(cx: &mut TestAppContext, opened: &Opened) -> String {
    let form = shown_form(cx, opened);
    form.read_with(cx, |form, cx| form.label_text(cx))
}

fn saves(opened: &Opened) -> Vec<RoutineCommand> {
    opened
        .fake
        .sent()
        .into_iter()
        .filter(|c| matches!(c, RoutineCommand::Create(_) | RoutineCommand::Update(..)))
        .collect()
}

fn full(label: &str) -> Routine {
    let mut made = routine(label);
    made.spec = spec(serde_json::json!({
        "label": label, "prompt": "Triage new issues", "kind": "bug",
        "program": "claude_code", "model": "opus", "effort": "high",
        "role": "reviewer", "runs_a_day": {"limit": 6}, "keep_runs": 7
    }));
    made
}

/// The list read again with `routines`, as after `routines_changed`.
fn read_again(cx: &mut TestAppContext, opened: &Opened, routines: Vec<Routine>) {
    opened
        .fake
        .set_list(common::routines::listing(routines, "2027-01-10T09:05:00Z"));
    cx.executor().advance_clock(REREAD_GAP);
    opened.state.update(cx, |state, cx| {
        state.dispatch(event(9, EventKind::RoutinesChanged {}), cx)
    });
    cx.executor().advance_clock(REREAD_GAP);
    frame(cx, opened.window);
}

#[gpui_kit::test]
fn new_routine_saves_and_selects_it(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    new_routine(cx, opened.window);
    type_text(cx, opened.window, "Start of day");
    press(cx, opened.window, "tab");
    type_text(cx, opened.window, "Plan the day");
    let made = routine("Start of day");
    opened.fake.answer_routine(Ok(made.clone()));
    click(cx, opened.window, SAVE_ID);
    let sent = saves(&opened);
    let [RoutineCommand::Create(SaveRoutine { routine, by })] = sent.as_slice() else {
        panic!("one create: {sent:?}");
    };
    assert_eq!(*by, ChangedBy::App);
    assert_eq!(
        (routine.label.as_str(), routine.prompt.as_str()),
        ("Start of day", "Plan the day")
    );
    assert!(form(cx, &opened).is_none(), "the form closed");
    assert_eq!(
        label_of(cx, opened.window, DETAIL_LABEL_ID).as_deref(),
        Some("Start of day")
    );
}

#[gpui_kit::test]
fn edit_saves_the_whole_routine(cx: &mut TestAppContext) {
    let triage = full("Triage");
    let opened = open(cx, vec![triage.clone()]);
    click(cx, opened.window, DETAIL_EDIT_ID);
    opened.fake.answer_routine(Ok(triage.clone()));
    click(cx, opened.window, SAVE_ID);
    let sent = saves(&opened);
    let [RoutineCommand::Update(id, save)] = sent.as_slice() else {
        panic!("one update: {sent:?}");
    };
    assert_eq!(*id, triage.id);
    assert_eq!(
        save.routine, triage.spec,
        "the whole routine, its role and caps too"
    );
}

#[gpui_kit::test]
fn a_refusal_shows_the_daemon_s_sentence_and_keeps_the_text(cx: &mut TestAppContext) {
    let opened = open(cx, vec![routine("Triage")]);
    click(cx, opened.window, DETAIL_EDIT_ID);
    retype(cx, opened.window, "Nightly deps");
    let sentence = "Another routine is called Nightly deps.";
    opened
        .fake
        .answer_routine(Err(api_error(422, "bad_routine", sentence)));
    click(cx, opened.window, SAVE_ID);
    assert_eq!(
        label_of(cx, opened.window, SAID_ID).as_deref(),
        Some(sentence)
    );
    assert_eq!(label_text(cx, &opened), "Nightly deps", "the text stays");
}

#[gpui_kit::test]
fn a_save_with_no_answer_says_so(cx: &mut TestAppContext) {
    let opened = open(cx, vec![routine("Triage")]);
    click(cx, opened.window, DETAIL_EDIT_ID);
    opened.fake.hold_answers();
    click(cx, opened.window, SAVE_ID);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_secs(1));
    frame(cx, opened.window);
    assert_eq!(
        label_of(cx, opened.window, SAID_ID).as_deref(),
        Some(SAVE_SILENT_TEXT)
    );
}

#[gpui_kit::test]
fn opening_a_changed_routine_marks_it_seen(cx: &mut TestAppContext) {
    let mut changed = routine("Triage");
    changed.changed_outside_app = true;
    let opened = open(cx, vec![changed.clone()]);
    click(cx, opened.window, DETAIL_EDIT_ID);
    assert_eq!(
        opened
            .fake
            .count(|c| *c == RoutineCommand::Seen(changed.id)),
        1
    );
}

#[gpui_kit::test]
fn delete_asks_then_deletes(cx: &mut TestAppContext) {
    let triage = routine("Triage");
    let opened = open(cx, vec![triage.clone()]);
    click(cx, opened.window, DETAIL_DELETE_ID);
    assert!(dialog_open(cx, opened.window), "it asks first");
    assert_eq!(
        opened
            .fake
            .count(|c| matches!(c, RoutineCommand::Delete(_))),
        0
    );
    click(cx, opened.window, DELETE_CONFIRM_ID);
    assert_eq!(
        opened
            .fake
            .count(|c| *c == RoutineCommand::Delete(triage.id)),
        1
    );
    assert!(
        !drawn(cx, opened.window, DETAIL_LABEL_ID),
        "the routine is gone"
    );
}

#[gpui_kit::test]
fn escape_on_the_delete_question_deletes_nothing(cx: &mut TestAppContext) {
    let opened = open(cx, vec![routine("Triage")]);
    click(cx, opened.window, DETAIL_DELETE_ID);
    press(cx, opened.window, "escape");
    assert!(!dialog_open(cx, opened.window));
    assert_eq!(
        opened
            .fake
            .count(|c| matches!(c, RoutineCommand::Delete(_))),
        0
    );
    assert!(
        focused(cx, opened.window, DETAIL_DELETE_ID),
        "the keyboard is back on Delete…"
    );
}

#[gpui_kit::test]
fn a_change_elsewhere_while_editing_keeps_the_text_and_says_so(cx: &mut TestAppContext) {
    let triage = routine("Triage");
    let opened = open(cx, vec![triage.clone()]);
    click(cx, opened.window, DETAIL_EDIT_ID);
    retype(cx, opened.window, "Typed here");
    let mut theirs = triage.clone();
    theirs.spec.label = "Changed there".into();
    theirs.updated_at = at("2027-01-10T09:04:00Z");
    read_again(cx, &opened, vec![theirs]);
    assert_eq!(
        label_of(cx, opened.window, CHANGED_ID).as_deref(),
        Some(CHANGED_ELSEWHERE_TEXT)
    );
    assert_eq!(
        label_text(cx, &opened),
        "Typed here",
        "never reloaded over the text"
    );
    opened.fake.answer_routine(Ok(triage.clone()));
    click(cx, opened.window, SAVE_ID);
    let sent = saves(&opened);
    let [RoutineCommand::Update(_, save)] = sent.as_slice() else {
        panic!("one update: {sent:?}");
    };
    assert_eq!(save.routine.label, "Typed here", "what is on screen");
}

#[gpui_kit::test]
fn a_routine_deleted_while_editing_can_be_saved_as_new(cx: &mut TestAppContext) {
    let triage = routine("Triage");
    let opened = open(cx, vec![triage.clone()]);
    click(cx, opened.window, DETAIL_EDIT_ID);
    retype(cx, opened.window, "Typed here");
    read_again(cx, &opened, vec![]);
    assert_eq!(
        label_of(cx, opened.window, CHANGED_ID).as_deref(),
        Some(DELETED_ELSEWHERE_TEXT)
    );
    assert_eq!(
        name_of(cx, opened.window, SAVE_ID).as_deref(),
        Some("Save routine")
    );
    opened.fake.answer_routine(Ok(triage));
    click(cx, opened.window, SAVE_ID);
    let sent = saves(&opened);
    let [RoutineCommand::Create(save)] = sent.as_slice() else {
        panic!("one create: {sent:?}");
    };
    assert_eq!(save.routine.label, "Typed here");
}

#[gpui_kit::test]
fn leaving_and_coming_back_keeps_the_form(cx: &mut TestAppContext) {
    let opened = open(cx, vec![routine("Triage")]);
    click(cx, opened.window, DETAIL_EDIT_ID);
    retype(cx, opened.window, "Typed here");
    click(cx, opened.window, BUTTON);
    assert!(!drawn(cx, opened.window, SAVE_ID), "the view left");
    click(cx, opened.window, BUTTON);
    assert!(
        !drawn(cx, opened.window, SAVE_ID),
        "the view opens on its cards"
    );
    press(cx, opened.window, "enter");
    assert_eq!(
        label_text(cx, &opened),
        "Typed here",
        "the routine's card shows its page as it was"
    );
}

#[gpui_kit::test]
fn the_form_opens_with_the_label_focused(cx: &mut TestAppContext) {
    let triage = routine("Triage");
    let opened = open(cx, vec![triage.clone()]);
    new_routine(cx, opened.window);
    assert!(label_focused(cx, &opened), "New routine");
    click(cx, opened.window, CANCEL_ID);
    common::routines::open_routine(cx, opened.window, triage.id);
    click(cx, opened.window, DETAIL_EDIT_ID);
    assert!(label_focused(cx, &opened), "Edit");
}

#[gpui_kit::test]
fn escape_closes_the_form_and_keeps_the_draft(cx: &mut TestAppContext) {
    let opened = open(cx, vec![routine("Triage")]);
    click(cx, opened.window, DETAIL_EDIT_ID);
    retype(cx, opened.window, "Typed here");
    press(cx, opened.window, "escape");
    assert!(form(cx, &opened).is_none(), "closed");
    assert!(
        focused(cx, opened.window, DETAIL_EDIT_ID),
        "the keyboard is back on Edit"
    );
    click(cx, opened.window, DETAIL_EDIT_ID);
    assert_eq!(label_text(cx, &opened), "Typed here", "the draft was kept");
}

#[gpui_kit::test]
fn cancel_drops_the_draft(cx: &mut TestAppContext) {
    let opened = open(cx, vec![routine("Triage")]);
    click(cx, opened.window, DETAIL_EDIT_ID);
    retype(cx, opened.window, "Typed here");
    click(cx, opened.window, CANCEL_ID);
    assert!(form(cx, &opened).is_none());
    click(cx, opened.window, DETAIL_EDIT_ID);
    assert_eq!(label_text(cx, &opened), "Triage", "a fresh form");
}

#[gpui_kit::test]
fn tab_goes_through_the_form_in_order(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    new_routine(cx, opened.window);
    assert!(label_focused(cx, &opened));
    press(cx, opened.window, "tab");
    let form = shown_form(cx, &opened);
    let prompt = with_window(cx, opened.window, |window, cx| {
        form.read(cx).prompt_focus(cx).is_focused(window)
    });
    assert!(prompt, "Label, then Prompt");
    for next in [
        HOW_ID,
        WHEN_ID,
        REPOSITORY_ID,
        KIND_ID,
        ADVANCED_ID,
        CANCEL_ID,
        SAVE_ID,
    ] {
        press(cx, opened.window, "tab");
        assert!(focused(cx, opened.window, next), "Tab reaches {next}");
    }
}

#[gpui_kit::test]
fn a_new_draft_in_the_app_says_as_send_chooses(cx: &mut TestAppContext) {
    let opened = open(cx, vec![]);
    new_routine(cx, opened.window);
    assert_eq!(
        name_of(cx, opened.window, REPOSITORY_ID).as_deref(),
        Some(AS_SEND_CHOOSES)
    );
}
