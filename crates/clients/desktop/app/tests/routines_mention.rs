//! The `@` mention in a routine's prompt: the menu it opens, what picking
//! sets, and the keys around it.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::routines::{listing, FakeRoutines};
use common::steps::{click, drawn, frame, label_of, with_window};
use common::ui::{open_shell_options, show_runtime};
use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext, WindowHandle};
use helmsmith_desktop_app::app::model::{Action, Connection};
use helmsmith_desktop_app::app::shell::Shell;
use helmsmith_desktop_app::app::views::mention_menu::{mention_item_id, MENTION_MENU_ID};
use helmsmith_desktop_app::app::views::routine_form::RoutineForm;
use helmsmith_desktop_app::app::views::routines_view::{
    RoutinesView, NEW_ROUTINE_ID, ROUTINES_VIEW,
};
use helmsmith_desktop_app::ShellOptions;
use helmsmith_protocol::intent::{CrewAs, FlowType, FlowTypeName};
use helmsmith_routines_model::mention::CHIEF_OF_STAFF;

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
}

/// The New routine form open, its prompt holding the keyboard; the daemon
/// accepts `flow_types`.
fn opened(cx: &mut TestAppContext, flow_types: Vec<FlowTypeName>) -> Opened {
    let mut list = listing(Vec::new(), "2027-01-10T09:00:00Z");
    list.flow_types = flow_types;
    let fake = FakeRoutines::default();
    fake.set_list(list);
    let mut options = ShellOptions {
        routine_commands: Some(Rc::new(fake)),
        command_timeout: Some(Duration::from_secs(5)),
        ..Default::default()
    };
    options
        .model
        .apply(Action::ConnectionChanged(Connection::Connected));
    let (window, shell) = open_shell_options(cx, options, (1200., 1400.));
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    let (list, studio, laptop, _) = common::routines::studio_with_laptop();
    show_runtime(cx, &state, &list, &studio, &laptop);
    frame(cx, window);
    click(cx, window, "full-view-routines");
    click(cx, window, NEW_ROUTINE_ID);
    let opened = Opened { window, shell };
    let form = form(cx, &opened).unwrap_or_else(|| panic!("the form is shown"));
    with_window(cx, window, |window, cx| {
        form.read(cx).prompt_focus(cx).focus(window, cx);
    });
    frame(cx, window);
    opened
}

fn form(cx: &mut TestAppContext, opened: &Opened) -> Option<Entity<RoutineForm>> {
    let made = opened
        .shell
        .read_with(cx, |shell, _| shell.full_view_made(ROUTINES_VIEW));
    let view = made
        .and_then(|view| view.downcast::<RoutinesView>().ok())
        .unwrap_or_else(|| panic!("the Routines view was made"));
    view.read_with(cx, |view, _| view.form().cloned())
}

fn shown_form(cx: &mut TestAppContext, opened: &Opened) -> Entity<RoutineForm> {
    form(cx, opened).unwrap_or_else(|| panic!("the form is shown"))
}

fn type_text(cx: &mut TestAppContext, opened: &Opened, text: &str) {
    with_window(cx, opened.window, |window, cx| window.input(text, cx));
    frame(cx, opened.window);
}

fn press(cx: &mut TestAppContext, opened: &Opened, key: &str) {
    with_window(cx, opened.window, |window, cx| window.press(key, cx));
    frame(cx, opened.window);
}

fn prompt(cx: &mut TestAppContext, opened: &Opened) -> String {
    let form = shown_form(cx, opened);
    form.read_with(cx, |form, cx| form.prompt_text(cx))
}

fn flow_type(cx: &mut TestAppContext, opened: &Opened) -> FlowType {
    let form = shown_form(cx, opened);
    form.read_with(cx, |form, _| form.flow_type().clone())
}

fn menu(cx: &mut TestAppContext, opened: &Opened) -> bool {
    drawn(cx, opened.window, MENTION_MENU_ID)
}

#[gpui_kit::test]
fn typing_at_opens_the_menu(cx: &mut TestAppContext) {
    let opened = opened(cx, vec![FlowTypeName::Solo]);
    type_text(cx, &opened, "Plan the day ");
    assert!(!menu(cx, &opened));
    type_text(cx, &opened, "@");
    assert!(menu(cx, &opened));
    assert_eq!(
        label_of(cx, opened.window, mention_item_id(0)).as_deref(),
        Some(CHIEF_OF_STAFF)
    );
}

#[gpui_kit::test]
fn a_greyed_item_cannot_be_picked(cx: &mut TestAppContext) {
    let opened = opened(cx, vec![FlowTypeName::Solo]);
    type_text(cx, &opened, "@chi");
    click(cx, opened.window, mention_item_id(0));
    assert_eq!(flow_type(cx, &opened), FlowType::Solo);
    assert_eq!(prompt(cx, &opened), "@chi");
    assert!(menu(cx, &opened), "nothing was picked");
}

#[gpui_kit::test]
fn picking_sets_how_it_s_done(cx: &mut TestAppContext) {
    let opened = opened(cx, vec![FlowTypeName::Solo, FlowTypeName::Crew]);
    type_text(cx, &opened, "Ask @chi");
    press(cx, &opened, "enter");
    assert_eq!(
        flow_type(cx, &opened),
        FlowType::Crew { r#as: CrewAs::Goal }
    );
    assert_eq!(prompt(cx, &opened), "Ask Chief of staff");
    assert!(!menu(cx, &opened));
    type_text(cx, &opened, " today");
    assert_eq!(
        prompt(cx, &opened),
        "Ask Chief of staff today",
        "the caret after the name"
    );
}

#[gpui_kit::test]
fn escape_leaves_the_text(cx: &mut TestAppContext) {
    let opened = opened(cx, vec![FlowTypeName::Solo, FlowTypeName::Crew]);
    type_text(cx, &opened, "@ch");
    assert!(menu(cx, &opened));
    press(cx, &opened, "escape");
    assert!(!menu(cx, &opened));
    assert_eq!(prompt(cx, &opened), "@ch");
    assert!(
        form(cx, &opened).is_some(),
        "the first Escape leaves the form open"
    );
    type_text(cx, &opened, "i");
    assert!(
        !menu(cx, &opened),
        "it stays closed while the caret is in that query"
    );
}

#[gpui_kit::test]
fn a_query_matching_nothing_shows_no_menu(cx: &mut TestAppContext) {
    let opened = opened(cx, vec![FlowTypeName::Solo, FlowTypeName::Crew]);
    type_text(cx, &opened, "ping @o");
    assert!(!menu(cx, &opened));
    type_text(cx, &opened, "ps-team");
    assert!(!menu(cx, &opened));
    assert_eq!(prompt(cx, &opened), "ping @ops-team");
}

#[gpui_kit::test]
fn enter_with_every_item_greyed_types_a_line_break(cx: &mut TestAppContext) {
    let opened = opened(cx, vec![FlowTypeName::Solo]);
    type_text(cx, &opened, "@chi");
    assert!(menu(cx, &opened));
    press(cx, &opened, "enter");
    assert_eq!(prompt(cx, &opened), "@chi\n");
    assert_eq!(flow_type(cx, &opened), FlowType::Solo);
}

#[gpui_kit::test]
fn the_menu_closes_when_the_caret_leaves_the_query(cx: &mut TestAppContext) {
    let opened = opened(cx, vec![FlowTypeName::Solo, FlowTypeName::Crew]);
    type_text(cx, &opened, "Plan @chi");
    assert!(menu(cx, &opened));
    press(cx, &opened, "left");
    assert!(menu(cx, &opened), "still in the query");
    for _ in 0..3 {
        press(cx, &opened, "left");
    }
    assert!(!menu(cx, &opened), "the caret is before the @");
}

/// The review's M6: with every item greyed, Up and Down are the prompt's:
/// the caret moves, and leaving the query closes the menu.
#[gpui_kit::test]
fn up_and_down_are_the_prompt_s_when_nothing_can_be_picked(cx: &mut TestAppContext) {
    let opened = opened(cx, vec![FlowTypeName::Solo]);
    type_text(cx, &opened, "first line\n@chi");
    assert!(menu(cx, &opened));
    press(cx, &opened, "up");
    assert!(!menu(cx, &opened), "the caret went up, out of the query");
}

/// The review's M6: the menu goes when the prompt loses the keyboard.
#[gpui_kit::test]
fn the_menu_goes_when_the_prompt_loses_the_keyboard(cx: &mut TestAppContext) {
    let opened = opened(cx, vec![FlowTypeName::Solo, FlowTypeName::Crew]);
    type_text(cx, &opened, "@chi");
    assert!(menu(cx, &opened));
    let form = shown_form(cx, &opened);
    with_window(cx, opened.window, |window, cx| {
        form.read(cx).label_focus(cx).focus(window, cx);
    });
    frame(cx, opened.window);
    assert!(!menu(cx, &opened));
}
